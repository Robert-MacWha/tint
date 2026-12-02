use std::{fs, path::Path};

use alloy::{
    primitives::{Address, B256, U64},
    providers::{Provider, ProviderBuilder},
    rpc::types::Filter,
};
use alloy_node_bindings::{Anvil, AnvilInstance};
use anyhow::{Context, ensure};
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use rand_core::{OsRng, RngCore};
use serde_json::Value;
use tokio::{net::TcpListener, process::Command};

const MAX_LOG_BLOCKS: u64 = 10_000;

#[tokio::test]
#[ignore = "deploys the testnet contracts and proves a transfer on Anvil"]
async fn wallet_uses_deployment_file() -> anyhow::Result<()> {
    // Give this deployment its own file, even if another Anvil is running.
    let chain_id = u64::from(u32::MAX) + u64::from(OsRng.next_u32());
    let anvil = Anvil::new().chain_id(chain_id).try_spawn()?;
    let alice_wallet = tempfile::tempdir()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    run(Command::new("just")
        .arg("deploy-local")
        .current_dir(&root)
        .env("RPC_URL", anvil.endpoint())
        .env_remove("ENTRY_POINT_ADDRESS")
        .env("FOUNDRY_BROADCAST", alice_wallet.path().join("broadcast")))
    .await?;

    let published = root.join(format!("deployments/{chain_id}.json"));
    let file = alice_wallet.path().join("deployment.json");
    fs::copy(&published, &file)?;
    fs::remove_file(published)?;
    let mut record: Value = serde_json::from_reader(fs::File::open(&file)?)?;
    assert_eq!(record["CHAIN_ID"], chain_id);
    let token = record["TOKEN"]
        .as_str()
        .context("missing TOKEN")?
        .to_owned();

    let rpc = capped_rpc(&anvil).await?;
    let key = B256::from_slice(&anvil.first_key().to_bytes()).to_string();
    let cli = |wallet: &Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tint-cli"));
        cmd.current_dir(wallet)
            .env_clear()
            .env("RPC_URL", &rpc)
            .env("PRIVATE_KEY", &key)
            .env("TINT_DEPLOYMENT", &file)
            .env("TINT_ADDRESS", Address::ZERO.to_string())
            .args(args);
        cmd
    };
    let bob_wallet = tempfile::tempdir()?;
    let funder = tempfile::tempdir()?;
    let alice = alice_wallet.path();
    let bob = bob_wallet.path();
    let alice_address = run(&mut cli(alice, &["account", "create", "alice"])).await?;
    let bob_address = run(&mut cli(bob, &["account", "create", "bob"])).await?;

    // Bob saves a snapshot with the first deposit. Alice first syncs after both deposits.
    run(&mut cli(
        bob,
        &["shield", alice_address.trim(), &token, "400"],
    ))
    .await?;
    let provider = ProviderBuilder::new().connect_http(anvil.endpoint_url());
    let _: () = provider
        .raw_request("anvil_mine".into(), (U64::from(MAX_LOG_BLOCKS + 1),))
        .await?;
    run(&mut cli(
        funder.path(),
        &["shield", alice_address.trim(), &token, "600"],
    ))
    .await?;
    run(&mut cli(
        alice,
        &["transfer", "alice", bob_address.trim(), &token, "900"],
    ))
    .await?;

    for (wallet, name, balance) in [(alice, "alice", 100), (bob, "bob", 900)] {
        let output = run(&mut cli(wallet, &["balance", name, "--token", &token])).await?;
        let expected = format!("{token}: {balance}");
        assert!(
            output
                .lines()
                .any(|line| line.eq_ignore_ascii_case(&expected))
        );
    }

    record["CHAIN_ID"] = (chain_id + 1).into();
    fs::write(alice.join("other.json"), serde_json::to_vec(&record)?)?;
    let wrong_chain = cli(alice, &["--deployment", "other.json", "sync"])
        .output()
        .await?;
    assert!(!wrong_chain.status.success());
    assert!(
        String::from_utf8(wrong_chain.stderr)?.contains(&format!("RPC is on chain {chain_id}"))
    );
    Ok(())
}

async fn run(cmd: &mut Command) -> anyhow::Result<String> {
    let output = cmd.output().await?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// Forwards wallet requests to Anvil with the log range limit used by hosted RPCs.
async fn capped_rpc(anvil: &AnvilInstance) -> anyhow::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let router = Router::new()
        .route("/", post(forward))
        .with_state((reqwest::Client::new(), anvil.endpoint()));
    tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(url)
}

async fn forward(
    State((client, upstream)): State<(reqwest::Client, String)>,
    Json(packet): Json<Value>,
) -> Result<Json<Value>, (StatusCode, &'static str)> {
    let calls = packet
        .as_array()
        .map_or(std::slice::from_ref(&packet), Vec::as_slice);
    for call in calls.iter().filter(|call| call["method"] == "eth_getLogs") {
        let filter: Filter = serde_json::from_value(call["params"][0].clone())
            .map_err(|_| (StatusCode::BAD_REQUEST, "invalid log filter"))?;
        if let Some((from, to)) = filter.get_from_block().zip(filter.get_to_block())
            && to.saturating_sub(from) >= MAX_LOG_BLOCKS
        {
            return Err((StatusCode::BAD_REQUEST, "eth_getLogs exceeds 10,000 blocks"));
        }
    }
    let response = client
        .post(upstream)
        .json(&packet)
        .send()
        .await
        .map_err(|_| (StatusCode::BAD_GATEWAY, "Anvil request failed"))?;
    response
        .json()
        .await
        .map(Json)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "invalid Anvil response"))
}
