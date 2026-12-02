use std::{collections::BTreeMap, env, fs};

use alloy::primitives::Address;
use anyhow::Context;
use serde::Deserialize;

/// Public addresses written by `just deploy` and `just deploy-local`.
#[derive(Clone, Debug, Deserialize)]
pub struct Deployment {
    #[serde(rename = "CHAIN_ID")]
    chain_id: u64,
    #[serde(flatten)]
    addresses: BTreeMap<String, Address>,
}

impl Deployment {
    pub fn read(path: &str) -> anyhow::Result<Self> {
        let file = fs::File::open(path).with_context(|| format!("opening {path}"))?;
        serde_json::from_reader(file).with_context(|| format!("invalid deployment file {path}"))
    }

    pub fn check_chain(&self, rpc_chain: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.chain_id == rpc_chain,
            "deployment is for chain {}, RPC is on chain {rpc_chain}",
            self.chain_id
        );
        Ok(())
    }
}

/// Explicit flags override the selected deployment. Without a file, use the environment.
pub fn address(
    name: &str,
    flag: Option<Address>,
    deployment: Option<&Deployment>,
) -> anyhow::Result<Address> {
    if let Some(address) = flag {
        return Ok(address);
    }
    if let Some(deployment) = deployment {
        return deployment
            .addresses
            .get(name)
            .copied()
            .with_context(|| format!("{name} is missing from the deployment file"));
    }
    env::var(name)
        .with_context(|| format!("set {name} or provide a deployment file"))?
        .parse()
        .with_context(|| format!("invalid address in {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_addresses_override_the_file() -> anyhow::Result<()> {
        let recorded = Address::with_last_byte(1);
        let override_address = Address::with_last_byte(2);
        let deployment = Deployment {
            chain_id: 1,
            addresses: BTreeMap::from([("TINT_ADDRESS".into(), recorded)]),
        };
        let file = Some(&deployment);
        assert_eq!(address("TINT_ADDRESS", None, file)?, recorded);
        assert_eq!(
            address("TINT_ADDRESS", Some(override_address), file)?,
            override_address
        );
        assert!(address("ADAPTER_ADDRESS", None, file).is_err());
        Ok(())
    }
}
