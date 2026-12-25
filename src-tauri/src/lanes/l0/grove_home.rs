//! Grove home mint through Core's existing member approval and sponsored call path.
//! Data source: pinned Grove deployment, active profile and checked chain RPC.
//! No account keys or caller-supplied deployment addresses enter this module.
use super::pq_call::{self, PqCallReady};

pub const REGISTRY: &str = "0x88F738b691eB7e8415872b03BA45eca574b44d1e";
pub const GENESIS: &str = "0xe369690404ecbcaeeeca7e9706ee0398e25c8d35e49c9752ff3fa94fdcdff82e";

fn check_profile(chain_id: u64, genesis: &str) -> Result<(), String> {
    if chain_id != 40204 || !genesis.eq_ignore_ascii_case(GENESIS) {
        return Err("This Grove deployment belongs to another network. Update the Grove profile before minting.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn grove_home_prepare(app: tauri::AppHandle) -> Result<PqCallReady, String> {
    crate::blocking::off_main(|| {
        let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
        let network = profile.ready().map_err(|e| e.to_string())?;
        check_profile(network.chain_id, &network.genesis_hash)?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        if rpc.chain_id().map_err(|e| e.to_string())? != 40204
            || !rpc
                .genesis_hash()
                .map_err(|e| e.to_string())?
                .eq_ignore_ascii_case(GENESIS)
        {
            return Err("The network does not match this Grove deployment.".to_string());
        }
        Ok(())
    })
    .await?;
    let state = grove_home_status(app.clone()).await?;
    if !state.eligible {
        return Err("Finish membership and node enrollment before opening a Grove home.".into());
    }
    if state.home_id.is_some() {
        return Err("Your membership already has a Grove home.".into());
    }
    let selector = &crate::contract_reader::normalize_address(REGISTRY)?;
    let data = format!("0x{}{}", hex::encode(&sha3_selector()), "00".repeat(32));
    pq_call::pq_call_prepare(app, selector.to_string(), "0".into(), data, None)
        .await
        .map_err(|e| e.to_string())
}

fn sha3_selector() -> [u8; 4] {
    use sha3::{Digest, Keccak256};
    let hash = Keccak256::digest(b"openHome(bytes32)");
    [hash[0], hash[1], hash[2], hash[3]]
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroveHomeStatus {
    pub eligible: bool,
    pub home_id: Option<String>,
}

#[tauri::command]
pub async fn grove_home_status(app: tauri::AppHandle) -> Result<GroveHomeStatus, String> {
    let account = pq_call::pq_call_account(app).await?;
    let address = account.address.ok_or("Set up your member account first.")?;
    crate::blocking::off_main(move || {
        let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
        let network = profile.ready().map_err(|e| e.to_string())?;
        check_profile(network.chain_id, &network.genesis_hash)?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        if rpc.chain_id().map_err(|e| e.to_string())? != 40204
            || !rpc.genesis_hash().map_err(|e| e.to_string())?.eq_ignore_ascii_case(GENESIS) {
            return Err("The Grove network does not match.".to_string());
        }
        let normalized = crate::contract_reader::normalize_address(&address)?;
        let member = rpc.eth_call(serde_json::json!({
            "to": "0x93D3c117b82B6337808A4a852D2cfA271b806285",
            "data": format!("0x{}{}{}", selector_hex("memberOf(address)"), "00".repeat(12), &normalized[2..])
        })).map_err(|e| e.to_string())?;
        let token = member.get(..32).ok_or("The member gate returned an invalid response.")?;
        if token.iter().all(|b| *b == 0) { return Ok(GroveHomeStatus { eligible: false, home_id: None }); }
        let home = rpc.eth_call(serde_json::json!({
            "to": REGISTRY,
            "data": format!("0x{}{}", selector_hex("homeOf(uint256)"), hex::encode(token))
        })).map_err(|e| e.to_string())?;
        if home.len() != 32 { return Err("The Grove registry returned an invalid response.".into()); }
        let home_id = if home.iter().all(|b| *b == 0) { None } else { Some(format!("0x{}", hex::encode(home))) };
        Ok(GroveHomeStatus { eligible: true, home_id })
    }).await
}

fn selector_hex(signature: &str) -> String {
    use sha3::{Digest, Keccak256};
    hex::encode(&Keccak256::digest(signature.as_bytes())[..4])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reroll_cannot_reuse_the_game_profile() {
        assert!(check_profile(40204, GENESIS).is_ok());
        assert!(check_profile(1, GENESIS).is_err());
        assert!(check_profile(40204, &format!("0x{}", "ab".repeat(32))).is_err());
    }
}
