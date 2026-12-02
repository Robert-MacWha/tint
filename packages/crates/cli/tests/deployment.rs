use std::{fs, path::Path, process::Command};

use alloy::primitives::{Address, B256};
use alloy_node_bindings::Anvil;
use anyhow::{Context, ensure};
use rand_core::{OsRng, RngCore};
use serde_json::Value;

#[test]
#[ignore = "deploys the testnet contracts and proves a transfer on Anvil"]
fn wallet_uses_deployment_file() -> anyhow::Result<()> {
    // Give this deployment its own file, even if another Anvil is running.
    let chain_id = u64::from(u32::MAX) + u64::from(OsRng.next_u32());
    let anvil = Anvil::new().chain_id(chain_id).try_spawn()?;
    let wallet = tempfile::tempdir()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let deploy = Command::new("just")
        .arg("deploy-local")
        .current_dir(&root)
        .env("RPC_URL", anvil.endpoint())
        .env_remove("ENTRY_POINT_ADDRESS")
        .env("FOUNDRY_BROADCAST", wallet.path().join("broadcast"))
        .output()?;
    ensure!(
        deploy.status.success(),
        "{}",
        String::from_utf8_lossy(&deploy.stderr)
    );

    let published = root.join(format!("deployments/{chain_id}.json"));
    let file = wallet.path().join("deployment.json");
    fs::copy(&published, &file)?;
    fs::remove_file(published)?;
    let mut record: Value = serde_json::from_reader(fs::File::open(&file)?)?;
    assert_eq!(record["CHAIN_ID"], chain_id);
    let token = record["TOKEN"]
        .as_str()
        .context("missing TOKEN")?
        .to_owned();

    let key = B256::from_slice(&anvil.first_key().to_bytes()).to_string();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tint-cli"))
            .current_dir(wallet.path())
            .env_clear()
            .env("RPC_URL", anvil.endpoint())
            .env("PRIVATE_KEY", &key)
            .env("TINT_DEPLOYMENT", "deployment.json")
            .env("TINT_ADDRESS", Address::ZERO.to_string())
            .args(args)
            .output()
    };
    for args in [
        vec!["account", "create", "alice"],
        vec!["account", "create", "bob"],
        vec!["shield", "alice", &token, "1000"],
        vec!["transfer", "alice", "bob", &token, "900"],
    ] {
        let output = cli(&args)?;
        ensure!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for (name, balance) in [("alice", 100), ("bob", 900)] {
        let output = cli(&["balance", name, "--token", &token])?;
        assert!(output.status.success());
        let expected = format!("{token}: {balance}");
        assert!(
            String::from_utf8(output.stdout)?
                .lines()
                .any(|line| line.eq_ignore_ascii_case(&expected))
        );
    }

    record["CHAIN_ID"] = (chain_id + 1).into();
    fs::write(
        wallet.path().join("other.json"),
        serde_json::to_vec(&record)?,
    )?;
    let wrong_chain = cli(&["--deployment", "other.json", "sync"])?;
    assert!(!wrong_chain.status.success());
    assert!(
        String::from_utf8(wrong_chain.stderr)?.contains(&format!("RPC is on chain {chain_id}"))
    );
    Ok(())
}
