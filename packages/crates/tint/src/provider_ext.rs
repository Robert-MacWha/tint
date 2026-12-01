use alloy_primitives::{Address, U256};
use alloy_provider::Provider;
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::SolCall;
use ark_bn254::Fr;

use crate::{abis::tint::Tint, fr::fr_to_b256, skew_mmr::SkewMmr};

type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Tint accessors for any alloy [`Provider`].
#[async_trait::async_trait]
pub trait TintProviderExt: Provider {
    /// Returns whether `nullifier` has been spent (`NullifierRegistry.isSpent`).
    async fn tint_is_spent(&self, tint: Address, nullifier: Fr) -> Result<bool, BoxError>;

    /// Checks `mmr`'s roots against the on-chain history slot selected by its count.
    async fn tint_verify_mmr(&self, tint: Address, mmr: &SkewMmr) -> Result<bool, BoxError>;
}

#[async_trait::async_trait]
impl<P: Provider> TintProviderExt for P {
    async fn tint_is_spent(&self, tint: Address, nullifier: Fr) -> Result<bool, BoxError> {
        let call = Tint::isSpentCall {
            nullifierHash: fr_to_b256(nullifier),
        };
        call_view(self, tint, call).await
    }

    async fn tint_verify_mmr(&self, tint: Address, mmr: &SkewMmr) -> Result<bool, BoxError> {
        let call = Tint::verifyFrontierCall {
            histCount: U256::from(mmr.len()),
            frontier: mmr.roots().into_iter().flatten().map(fr_to_b256).collect(),
        };
        call_view(self, tint, call).await
    }
}

async fn call_view<P: Provider + ?Sized, C: SolCall>(
    provider: &P,
    to: Address,
    call: C,
) -> Result<C::Return, BoxError> {
    let tx = TransactionRequest::default()
        .to(to)
        .input(call.abi_encode().into());
    let result = provider.call(tx).await?;
    Ok(C::abi_decode_returns(&result)?)
}
