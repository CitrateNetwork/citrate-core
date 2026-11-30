//! The circom 2 witness calculator (`semaphore-<depth>.wasm`), run in the wasmi interpreter.
//!
//! Only a [`PinnedArtifact`] of kind Wasm is accepted, so the bytes were hashed and matched to the
//! pin before this module parses them. The ABI is circom 2's (the same calls as circom_runtime's
//! `WitnessCalculatorCircom2`): values go in and out through the shared read/write memory as eight
//! little-endian u32 limbs; inputs are addressed by the 64-bit FNV-1a hash of the signal name.
//!
//! Secret handling: the secret enters as limbs written straight into the instance's memory. The
//! runtime's message hooks are no-ops (circuit messages can carry signal values, so nothing is
//! printed or logged). When the witness has been read out, the whole linear memory is overwritten
//! with zeros before the store is dropped. Limits that remain (for the L9 review): values the
//! interpreter held in its own registers and value stack are not wiped by this code; they live in
//! wasmi-owned buffers that are freed with the store.

use ark_bn254::Fr;
use ark_ff::{BigInt, PrimeField};
use wasmi::{
    Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
};
use zeroize::{Zeroize, Zeroizing};

use crate::artifact::{ArtifactKind, PinnedArtifact};
use crate::field::U256;
use crate::secret::{SecretScalar, Witness};

/// The circuit's linear memory may grow to at most this many bytes (the Semaphore calculators
/// start at about 3 MB).
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;

/// BN254 scalar field modulus r, little-endian u32 limbs (what getRawPrime returns).
const R_LIMBS32: [u32; 8] = [
    0xf0000001, 0x43e1f593, 0x79b97091, 0x2833e848, 0x8181585d, 0xb85045b6, 0xe131a029, 0x30644e72,
];

#[derive(Debug, PartialEq, Eq)]
pub enum WitnessError {
    /// The artifact is not a witness calculator.
    WrongArtifact,
    /// The wasm is not a circom 2 calculator over BN254 with the expected interface.
    Interface(&'static str),
    /// The circuit rejected the inputs (circom exceptionHandler code: 4 = an assert failed,
    /// e.g. a secret not below the Baby Jubjub subgroup order).
    CircuitRejected(i32),
    /// The interpreter stopped for another reason (no detail kept: it may name values).
    Trap,
    /// An input was refused before it reached the circuit.
    BadInput(&'static str),
}

impl std::fmt::Display for WitnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WitnessError::WrongArtifact => write!(f, "not a witness calculator artifact"),
            WitnessError::Interface(w) => write!(f, "witness calculator interface: {w}"),
            WitnessError::CircuitRejected(c) => {
                write!(f, "the membership circuit rejected the inputs (code {c})")
            }
            WitnessError::Trap => write!(f, "the witness calculator stopped"),
            WitnessError::BadInput(w) => write!(f, "membership proof input refused: {w}"),
        }
    }
}

impl std::error::Error for WitnessError {}

/// Semaphore v4 circuit inputs other than the secret. Field elements as canonical U256 values.
pub struct PublicPathInputs<'a> {
    /// Number of real siblings (the LeanIMT depth of the attestor's tree); at most the circuit depth.
    pub merkle_proof_length: u32,
    /// Leaf index; its low `merkle_proof_length` bits are the path bits.
    pub merkle_proof_index: u64,
    /// Exactly `depth` siblings, zero-padded after `merkle_proof_length`.
    pub merkle_proof_siblings: &'a [U256],
    /// hash(message) and hash(scope) (keccak256 >> 8), as the verifier recomputes them.
    pub message_hash: U256,
    pub scope_hash: U256,
}

struct HostState {
    limits: StoreLimits,
    /// exceptionHandler's code, kept so the error names it (codes carry no secret).
    exception: Option<i32>,
}

/// 64-bit FNV-1a of a signal name, split as circom expects (most significant half first).
pub(crate) fn fnv_halves(name: &str) -> (i32, i32) {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    ((h >> 32) as u32 as i32, h as u32 as i32)
}

fn limbs32(v: &U256) -> [u32; 8] {
    let l = v.to_limbs_le();
    let mut out = [0u32; 8];
    for i in 0..4 {
        out[2 * i] = l[i] as u32;
        out[2 * i + 1] = (l[i] >> 32) as u32;
    }
    out
}

struct Calc {
    store: Store<HostState>,
    instance: wasmi::Instance,
    write_shared: TypedFunc<(i32, i32), ()>,
    read_shared: TypedFunc<i32, i32>,
}

impl Calc {
    fn func<P: wasmi::WasmParams, R: wasmi::WasmResults>(
        &self,
        name: &'static str,
    ) -> Result<TypedFunc<P, R>, WitnessError> {
        self.instance
            .get_typed_func::<P, R>(&self.store, name)
            .map_err(|_| WitnessError::Interface(name))
    }

    fn trap(&self) -> WitnessError {
        match self.store.data().exception {
            Some(code) => WitnessError::CircuitRejected(code),
            None => WitnessError::Trap,
        }
    }

    fn write_limbs(&mut self, limbs: &[u32; 8]) -> Result<(), WitnessError> {
        for (j, w) in limbs.iter().enumerate() {
            self.write_shared
                .call(&mut self.store, (j as i32, *w as i32))
                .map_err(|_| self.trap())?;
        }
        Ok(())
    }

    fn read_limbs(&mut self, out: &mut [u32; 8]) -> Result<(), WitnessError> {
        for (j, w) in out.iter_mut().enumerate() {
            *w = self
                .read_shared
                .call(&mut self.store, j as i32)
                .map_err(|_| self.trap())? as u32;
        }
        Ok(())
    }

    /// Overwrites the instance's whole linear memory with zeros.
    fn wipe(&mut self) {
        if let Some(mem) = self.instance.get_memory(&self.store, "memory") {
            // zeroize: volatile writes, not removable as dead stores before the free.
            mem.data_mut(&mut self.store).zeroize();
        }
    }
}

impl Drop for Calc {
    fn drop(&mut self) {
        self.wipe();
    }
}

fn instantiate(wasm: &PinnedArtifact) -> Result<Calc, WitnessError> {
    let engine = Engine::new(&Config::default());
    let module =
        Module::new(&engine, wasm.bytes()).map_err(|_| WitnessError::Interface("module"))?;
    let state = HostState {
        limits: StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .instances(1)
            .build(),
        exception: None,
    };
    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    let mut linker = <Linker<HostState>>::new(&engine);
    let link = |e| -> WitnessError {
        let _ = e;
        WitnessError::Interface("imports")
    };
    linker
        .func_wrap(
            "runtime",
            "exceptionHandler",
            |mut caller: Caller<'_, HostState>, code: i32| -> Result<(), wasmi::Error> {
                caller.data_mut().exception = Some(code);
                Err(wasmi::Error::new("circuit exception"))
            },
        )
        .map_err(link)?;
    // Message hooks: silent on purpose (circuit messages may carry witness values).
    linker
        .func_wrap("runtime", "printErrorMessage", || {})
        .map_err(link)?;
    linker
        .func_wrap("runtime", "writeBufferMessage", || {})
        .map_err(link)?;
    linker
        .func_wrap("runtime", "showSharedRWMemory", || {})
        .map_err(link)?;
    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(|_| WitnessError::Interface("instantiate"))?;
    // Grow the linear memory to its full size now, before any secret is written: a later grow
    // would reallocate the buffer and free the old one (holding secret limbs) without a wipe.
    let mem = instance
        .get_memory(&store, "memory")
        .ok_or(WitnessError::Interface("memory"))?;
    presize_memory(&mut store, &mem, MAX_MEMORY_BYTES)?;
    let write_shared = instance
        .get_typed_func::<(i32, i32), ()>(&store, "writeSharedRWMemory")
        .map_err(|_| WitnessError::Interface("writeSharedRWMemory"))?;
    let read_shared = instance
        .get_typed_func::<i32, i32>(&store, "readSharedRWMemory")
        .map_err(|_| WitnessError::Interface("readSharedRWMemory"))?;
    Ok(Calc {
        store,
        instance,
        write_shared,
        read_shared,
    })
}

/// Runs the pinned calculator on (secret, path inputs) and returns the full witness.
pub fn calculate(
    wasm: &PinnedArtifact,
    secret: &SecretScalar,
    inputs: &PublicPathInputs<'_>,
) -> Result<Witness, WitnessError> {
    if wasm.kind() != ArtifactKind::Wasm {
        return Err(WitnessError::WrongArtifact);
    }
    let depth = wasm.depth();
    if inputs.merkle_proof_siblings.len() != depth as usize {
        return Err(WitnessError::BadInput(
            "sibling count is not the circuit depth",
        ));
    }
    // Semaphore 4.14.5 does not range-check the length; a length above the depth proves root 0
    // (chain A2K-05). Refuse it here as well.
    if inputs.merkle_proof_length == 0 || inputs.merkle_proof_length > depth {
        return Err(WitnessError::BadInput(
            "merkle proof length outside 1..depth",
        ));
    }
    if inputs.merkle_proof_length < 64
        && inputs.merkle_proof_index >> inputs.merkle_proof_length != 0
    {
        return Err(WitnessError::BadInput(
            "leaf index does not fit the proof length",
        ));
    }
    for v in inputs
        .merkle_proof_siblings
        .iter()
        .chain([&inputs.message_hash, &inputs.scope_hash])
    {
        if Fr::from_bigint(BigInt::new(v.to_limbs_le())).is_none() {
            return Err(WitnessError::BadInput("a public input is not below r"));
        }
    }

    let mut c = instantiate(wasm)?;
    let get_version: TypedFunc<(), i32> = c.func("getVersion")?;
    let n32: TypedFunc<(), i32> = c.func("getFieldNumLen32")?;
    let raw_prime: TypedFunc<(), ()> = c.func("getRawPrime")?;
    let init: TypedFunc<i32, ()> = c.func("init")?;
    let signal_size: TypedFunc<(i32, i32), i32> = c.func("getInputSignalSize")?;
    let set_input: TypedFunc<(i32, i32, i32), ()> = c.func("setInputSignal")?;
    let input_size: TypedFunc<(), i32> = c.func("getInputSize")?;
    let witness_size: TypedFunc<(), i32> = c.func("getWitnessSize")?;
    let get_witness: TypedFunc<i32, ()> = c.func("getWitness")?;

    if get_version.call(&mut c.store, ()).map_err(|_| c.trap())? != 2 {
        return Err(WitnessError::Interface("not a circom 2 calculator"));
    }
    if n32.call(&mut c.store, ()).map_err(|_| c.trap())? != 8 {
        return Err(WitnessError::Interface("field is not 256-bit"));
    }
    raw_prime.call(&mut c.store, ()).map_err(|_| c.trap())?;
    let mut prime = [0u32; 8];
    c.read_limbs(&mut prime)?;
    if prime != R_LIMBS32 {
        return Err(WitnessError::Interface(
            "field is not the BN254 scalar field",
        ));
    }
    init.call(&mut c.store, 0).map_err(|_| c.trap())?;

    // (name, values). The secret goes first and its limbs stay in wiping containers.
    let set = |c: &mut Calc,
               name: &str,
               values: &mut dyn Iterator<Item = Zeroizing<[u32; 8]>>,
               expect: usize|
     -> Result<usize, WitnessError> {
        let (msb, lsb) = fnv_halves(name);
        let size = signal_size
            .call(&mut c.store, (msb, lsb))
            .map_err(|_| c.trap())?;
        if size < 0 || size as usize != expect {
            return Err(WitnessError::Interface("input signal size"));
        }
        let mut n = 0usize;
        for v in values {
            c.write_limbs(&v)?;
            set_input
                .call(&mut c.store, (msb, lsb, n as i32))
                .map_err(|_| c.trap())?;
            n += 1;
        }
        Ok(n)
    };
    let mut count = 0usize;
    count += set(
        &mut c,
        "secret",
        &mut std::iter::once(secret.limbs32_le()),
        1,
    )?;
    count += set(
        &mut c,
        "merkleProofLength",
        &mut std::iter::once(Zeroizing::new(limbs32(&U256::from_u64(u64::from(
            inputs.merkle_proof_length,
        ))))),
        1,
    )?;
    count += set(
        &mut c,
        "merkleProofIndex",
        &mut std::iter::once(Zeroizing::new(limbs32(&U256::from_u64(
            inputs.merkle_proof_index,
        )))),
        1,
    )?;
    count += set(
        &mut c,
        "merkleProofSiblings",
        &mut inputs
            .merkle_proof_siblings
            .iter()
            .map(|s| Zeroizing::new(limbs32(s))),
        depth as usize,
    )?;
    count += set(
        &mut c,
        "scope",
        &mut std::iter::once(Zeroizing::new(limbs32(&inputs.scope_hash))),
        1,
    )?;
    count += set(
        &mut c,
        "message",
        &mut std::iter::once(Zeroizing::new(limbs32(&inputs.message_hash))),
        1,
    )?;
    if count as i64 != i64::from(input_size.call(&mut c.store, ()).map_err(|_| c.trap())?) {
        return Err(WitnessError::Interface("not every input was set"));
    }

    let n = witness_size.call(&mut c.store, ()).map_err(|_| c.trap())?;
    if n <= 0 {
        return Err(WitnessError::Interface("witness size"));
    }
    let mut w = Witness(Vec::with_capacity(n as usize));
    let mut limbs = Zeroizing::new([0u32; 8]);
    for i in 0..n {
        get_witness.call(&mut c.store, i).map_err(|_| c.trap())?;
        c.read_limbs(&mut limbs)?;
        let mut l64 = [0u64; 4];
        for k in 0..4 {
            l64[k] = u64::from(limbs[2 * k]) | (u64::from(limbs[2 * k + 1]) << 32);
        }
        let v = Fr::from_bigint(BigInt::new(l64));
        l64.zeroize();
        w.0.push(v.ok_or(WitnessError::Interface("witness value not below r"))?);
    }
    drop(c); // wipes the linear memory
    Ok(w)
}

/// Grows `mem` to the smaller of its declared maximum and `cap_bytes`, so the interpreter never
/// reallocates it once secrets are in it (wasmi frees an outgrown buffer without wiping it).
fn presize_memory<T>(
    store: &mut Store<T>,
    mem: &wasmi::Memory,
    cap_bytes: usize,
) -> Result<(), WitnessError> {
    const PAGE: u64 = 65_536;
    let cap_pages = cap_bytes as u64 / PAGE;
    let max_pages = mem.ty(&*store).maximum().unwrap_or(cap_pages);
    let target = max_pages.min(cap_pages);
    let cur = mem.size(&*store);
    if target > cur {
        mem.grow(&mut *store, target - cur)
            .map_err(|_| WitnessError::Interface("memory presize"))?;
    }
    Ok(())
}

#[cfg(test)]
mod presize_tests {
    use super::*;

    /// A minimal module exporting a memory with 1 initial page and a 4-page maximum.
    fn tiny_module() -> Vec<u8> {
        vec![
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic, version
            0x05, 0x04, 0x01, 0x01, 0x01,
            0x04, // memory section: 1 memory, limits min 1 max 4
            0x07, 0x0a, 0x01, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02,
            0x00, // export "memory"
        ]
    }

    /// RED TEST (I3-4 zeroize): the linear memory is grown to its full size before any secret is
    /// written, so the interpreter never reallocates (and frees, unwiped) a buffer that held one.
    #[test]
    fn memory_is_presized_before_secrets_are_written() {
        let engine = Engine::new(&Config::default());
        let module = Module::new(&engine, &tiny_module()[..]).expect("module");
        let mut store = Store::new(&engine, ());
        let instance = <Linker<()>>::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .expect("instance");
        let mem = instance.get_memory(&store, "memory").expect("memory");
        assert_eq!(mem.size(&store), 1);
        presize_memory(&mut store, &mem, MAX_MEMORY_BYTES).expect("presize");
        assert_eq!(mem.size(&store), 4, "grown to the module's maximum");
        // A cap below the module maximum is respected.
        let instance2 = <Linker<()>>::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .expect("instance");
        let mem2 = instance2.get_memory(&store, "memory").expect("memory");
        presize_memory(&mut store, &mem2, 2 * 65_536).expect("presize");
        assert_eq!(mem2.size(&store), 2, "grown to the byte cap");
    }
}
