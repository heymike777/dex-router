//! Native SOL cycles. The signed builder puts prepare first and check last.
//! Reuse the deployed 56-byte snapshot without treating the legacy USDC field
//! as a token balance in V2. A completed check consumes the marker.
use crate::error::ErrorCode;
use crate::*;
use anchor_spl::token::{Mint, Token, TokenAccount};

const SOL_V2: u64 = u64::from_le_bytes(*b"SOLV2ACT");

#[derive(Accounts)]
pub struct PrepareSolV2<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(
        init, payer = payer, seeds = [ARBITRAGE_OUTPUT_SEED, payer.key().as_ref()], bump,
        token::mint = mint, token::authority = payer
    )]
    pub output: Account<'info, TokenAccount>,
    #[account(address = wsol_program::id())]
    pub mint: Account<'info, Mint>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
    #[account(
        init_if_needed, payer = payer, space = ProfitSnapshot::SPACE,
        seeds = [PROFIT_SNAPSHOT_SEED, payer.key().as_ref()], bump
    )]
    pub profit_snapshot: Account<'info, ProfitSnapshot>,
}

fn required_balance(
    after_init: u64,
    output: u64,
    snapshot_rent: u64,
    fee: u64,
    gain: u64,
) -> Result<u64> {
    require!(gain > 0 && fee > 0, ErrorCode::ProfitGuardNoProfit);
    after_init
        .checked_add(output)
        .and_then(|n| n.checked_add(snapshot_rent))
        .and_then(|n| n.checked_add(fee))
        .and_then(|n| n.checked_add(gain))
        .ok_or_else(|| error!(ErrorCode::CalculationError))
}

pub fn prepare_sol_v2_handler(ctx: Context<PrepareSolV2>, fee: u64, gain: u64) -> Result<()> {
    let a = ctx.accounts;
    let s = &mut a.profit_snapshot;
    require!(a.output.amount == 0, ErrorCode::InvalidTokenAccount);
    let rent = if s.owner == Pubkey::default() {
        s.get_lamports()
    } else {
        require_keys_eq!(s.owner, a.payer.key(), ErrorCode::InvalidSigner);
        0
    };
    // Both initializations precede the handler. Count the entire output balance
    // so even unsolicited lamports cannot turn an old refund into a profit.
    s.sol_lamports =
        required_balance(a.payer.lamports(), a.output.get_lamports(), rent, fee, gain)?;
    s.owner = a.payer.key();
    s.usdc_amount = SOL_V2;
    Ok(())
}

#[derive(Accounts)]
pub struct ProfitCheckSolV2<'info> {
    pub payer: Signer<'info>,
    #[account(mut, seeds = [PROFIT_SNAPSHOT_SEED, payer.key().as_ref()], bump)]
    pub profit_snapshot: Account<'info, ProfitSnapshot>,
}

pub fn profit_check_sol_v2_handler(ctx: Context<ProfitCheckSolV2>) -> Result<()> {
    let s = &mut ctx.accounts.profit_snapshot;
    let payer = &ctx.accounts.payer;
    require_keys_eq!(s.owner, payer.key(), ErrorCode::InvalidSigner);
    require!(s.usdc_amount == SOL_V2, ErrorCode::ProfitGuardNoProfit);
    require!(
        payer.lamports() >= s.sol_lamports,
        ErrorCode::ProfitGuardNoProfit
    );
    s.usdc_amount = 0;
    s.sol_lamports = 0;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fee_and_cold_rent_are_counted_once() {
        assert_eq!(required_balance(12, 8, 0, 5, 1).unwrap(), 26);
        assert_eq!(required_balance(9, 8, 3, 5, 1).unwrap(), 26);
        assert!(required_balance(12, 8, 3, 5, 0).is_err());
        assert!(required_balance(12, 8, 3, 0, 1).is_err());
        assert!(required_balance(u64::MAX - 16, 8, 3, 5, 1).is_err());
    }
}
