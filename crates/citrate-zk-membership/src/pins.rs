//! sha256 pins of the Semaphore circuit artifacts and verification keys.
//!
//! Source of truth: citrate-chain `docs/tok1b/I3-1_MEMBERSHIP_CIRCUIT.md` section 3 (chain PR #525),
//! where TOK-ZK checked, for every depth 1..32, that the verification key exported from the zkey
//! equals the key vendored in the on-chain `SemaphoreVerifier`. Production artifacts of the PSE
//! "Semaphore Binary Merkle Root Fix" phase-2 ceremony, release 4.13.0 (every v4.0.0..v4.12.x key is
//! unsafe). A pin change is a reviewed change with a remediation-register row, never a refresh.
//!
//! `tests/artifact_pin_tests.rs` holds a digest of this whole table, computed from the chain doc's
//! rows, so one edited pin fails the build's tests.

/// Artifact release on snark-artifacts.pse.dev (the circuit; the npm packages are v4.14.5).
pub const ARTIFACT_RELEASE: &str = "4.13.0";

/// Smallest and largest tree depth with a circuit and a verification key.
pub const MIN_DEPTH: u32 = 1;
pub const MAX_DEPTH: u32 = 32;

/// sha256 of `verification-keys.json` in `@semaphore-protocol/proof@4.14.5` (X6 item 6).
pub const VK_JSON_SHA256: &str = "d96ec60593b6fc2334f1f04e008e07425d5536d7777f6ac21d996fc80779b3c9";

/// sha256 of `semaphore-<depth>.wasm`, index = depth - 1.
pub const WASM_SHA256: [&str; 32] = [
    "70289ef3bdfa86e97debdb227e76721b392f45b5e73d5e7136d93a04dce0dff9", // depth 1
    "877a989a8881ff6651866cfa32088f60e4abcb02a26f2e995868dfabd7f9385b", // depth 2
    "48e15502f710be0a623d573d472edeeaf918fd5eee0b2ca9b407c4e4f20d12f2", // depth 3
    "ec0ed0ae7eb0264070b36a247cf4aad8157c5550f0731d3462019526e5e9ae4f", // depth 4
    "74ee373fc66bf81ca89de52602b555f16ef0e54c0e36e5b69c6e109d146acfb5", // depth 5
    "432293aa5c8e7d503148824ff17a8ad7318058a656af568837f30675d867827e", // depth 6
    "3ba75768d5dfbee9d52b732b69eefb1725c8c356a3de9c2f2a71dbc401a0ea61", // depth 7
    "4edc07444a1d48d09014c963e315d3351b6e12838d83fcb1962071614b1c94b9", // depth 8
    "a75f9d92dc826629e3490596ec99055bbecc006050dee6bf8e81b99c9a54f16a", // depth 9
    "1e9e1e3ad9917164bc96c751e32fae724400b92063f5a2cfd22ca64674bf4f96", // depth 10
    "8261bedcadf797674ebf89fa3ed09e4cd37747bb77c8b21379f9d7c582ed8189", // depth 11
    "3b7c0b34b00e5c87946d6e1689c05ce75f2dd93618ceb803dd369ff6ad65876e", // depth 12
    "517a55315564fc1622aee17df0ec4579aacf7f2c21753887016f728c9ce1596c", // depth 13
    "7a525e7c179b16731de40f902563200480dce98d7015ddda634de5da344b9f6b", // depth 14
    "d6c588754c6f1af9555cb14bbf01091116c7dbc605adc3cedd4ed644a5800c60", // depth 15
    "06df31461d17db86897fc234f0e6e5f5e2f6add1b8c821b5c6ae75030b3e0d7c", // depth 16
    "c8a9fa66d491cc6a14daba40060d53659c99ca9d9b1277cc48c1a174cb5947c4", // depth 17
    "70e2ac9d915265708742c4d8dbbe20662b22f701d9e78745c5bc2a0262093317", // depth 18
    "18f939aca1233779a75c8bbfb69f0ffb6a146a88b2c1160cb9265f9357f1a706", // depth 19
    "6f71e55586929e520e76027ebe067daac8b41e2f4b8057313a5fd0304e1e44ee", // depth 20
    "5bb3cb390c6a62c7317c3004d7a8f3fab44bcc4d879d327ec1a26a9e983025b5", // depth 21
    "79d95ebdac70924fff9c507911693cc5f5edc5330a96d86b2123b53f03b58642", // depth 22
    "53a29c9237badd0965a3d0e004dc727a455071ac48f4050c9febcc0a4708725d", // depth 23
    "0ea5d513aaf0c340c5a2bbb1ed60ed6d5843ad162dabcab95dd35c9fb3960b1b", // depth 24
    "2f1b63ecd98acf5b621144e7dceac3c1aaa0f71b58b0d7ac9dd51c9cb6e18143", // depth 25
    "29031da511ac66be34f4d215eb836d45961e6ada73676056d60342c78bfe7224", // depth 26
    "6801d5e339e29ff88e886970c162dc75fd59edb5b22b970dafd9f8d7cc680954", // depth 27
    "d32b206277f6c4b64d73a7b0fa9317b3659b25cccb82ad54529f0049d5cb9622", // depth 28
    "43b7015494de8af35e3f8f566fbdc2e21d6900d75fb9c63aa298f8629e466d91", // depth 29
    "f9f7ebeef01bd01dc5fc598afd51e7eea24657f75221a0ab0998d7773820d707", // depth 30
    "8d26ceed0ee85cd427685a302a9346104a32dd7543cc354b77f8c19f5e9a670d", // depth 31
    "528333d1247f585d33c5a40f46053fb7f8b1f5b8b8fa29118abfc47a60921dc5", // depth 32
];
/// sha256 of `semaphore-<depth>.zkey`, index = depth - 1.
pub const ZKEY_SHA256: [&str; 32] = [
    "471a978875f91411b21ba5a2fbea41df30ec45eb23e3ac045edf7f30a2846a08", // depth 1
    "110e2d9de78730aa4f5c78c75017cfe4d769b4b7ce60f58484fb14733d7b0f35", // depth 2
    "c36653c42784df35a01f3d93415af9ad8292a540f8deb134a6a34a01752a89d3", // depth 3
    "90c94bad7ad97eeb9314750e443d84da783e38a21f55538d72b10d258064f6e6", // depth 4
    "a1431c24dc49e98d07d48e7bdacc002875bcb02a799d9156c6aa6bcbe0838926", // depth 5
    "24a7ef2c7f4c809a502e876cb3295535a73710ec7bc3827b5a15018e434a674a", // depth 6
    "d77851ee4bd496c6b5f70fbfa550f113a89bad972efd4c541267e566163d0600", // depth 7
    "d02521afe7133a97421244374d4bc005c1ebd7d7cf7c51e88b7e99fdaf183146", // depth 8
    "0eae4df76414b885a2f0793740330de896ab13f07504f97c81b5fe92868ce90e", // depth 9
    "f644af6753be9d48454d8f9bb74bf2e9a416dd7d1a704c3cf1d50e535969a19a", // depth 10
    "04d46b1be01a5ff56129318e64f3ec2c833277674a6cb787ca562893de2ec49d", // depth 11
    "3beb3d676455cca9c7c66f34a6147f8ba213b1db1812e2c1be2c00f129477229", // depth 12
    "54378ba8d31fff7c89857228cb9dc089e837f6c8b256ab0a1b8c8cdbdcf815f9", // depth 13
    "2e85d8f4a841bc0d1e223316082d3f64c855ff52083a53278dae92f49b54ff9e", // depth 14
    "076f4d7e6e2484f4cd19226b5ef622f36f6de7a99e44570e4b29c9d4fb0dfca0", // depth 15
    "948763c7315a337b7722c0344a28af4be66fbbc618474d6dbe9036e799d1a3b5", // depth 16
    "5c750bf1fdec2b1bb4b04f66a4e64c08215c9f3f862ffb3f35de511cc6417112", // depth 17
    "ef278d79e103d6944be80428ad65acdef22bdd6fe32f95a8f0ed182e1b6601ce", // depth 18
    "7329ed1332c163788b36da10be73ac3eb004fbf1b8b308e1778cf815dd209e3b", // depth 19
    "33f9a067a80c7daf90e085449073613a9559a1904dd40aeb6d603afb7988c2cc", // depth 20
    "f5c502f249c5b11d8f87889a3c8a42f9b6b6c30ac0d37629c389a15883191793", // depth 21
    "2e5c4eec112cbaab97cb54897aa4640acce0b66a98d5a612840d794403dfdbd7", // depth 22
    "0cc98beaec499a27fb30d94316780ac61ec41e8c6fce4f79fe0af63ba3783621", // depth 23
    "b02f7c575b5057adf85d2d15f2aa274fd3c964d4ec9f0184d032fec94513263a", // depth 24
    "61e799d74d3d2628dbf12ed8d50b46b050baf5130b88da36e3b516c7b8b6ce85", // depth 25
    "8c358355090cd238acdd0b519004d84012f8b98a3c017c1926d93be9a0e8d401", // depth 26
    "acac2a49f009661188f5374cc8e499ec717b3316e8dc8cce07fe6e0a1c076d37", // depth 27
    "639dce9a7cb1ad94eeb367ae8cbe72f3a2108198a3458917b266a352885e89ad", // depth 28
    "9d29520b970b9e36df899a83d6ae22411db1c7478ace4ae73a0b7273eb19c11f", // depth 29
    "a4668a81cd85fdbd160befafe9e764ad846704c9b32ba875c1e29da87df4e4b8", // depth 30
    "c36a97eff543ff8df8079f84f9ef38ae078d691aaf1295545b66edc47309ecac", // depth 31
    "2e5f7a9f880c337134ee4c7fc4e53573813b4c9c6ae46221c0b56e7992304650", // depth 32
];
