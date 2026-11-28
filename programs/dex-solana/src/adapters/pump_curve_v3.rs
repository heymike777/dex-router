//! New Pump bonding-curve v3 ABI, distinct from PumpSwap and the disabled legacy
//! pumpfun adapter. NON-NATIVE quote only until WSOL settlement is VM-qualified.
use super::common::{before_check, invoke_process, DexProcessor};
use crate::{authority_pda, error::ErrorCode, pumpfun_program, wsol_program, HopAccounts};
use anchor_lang::{prelude::*, solana_program::instruction::Instruction};
use anchor_spl::token_2022::spl_token_2022::{
    extension::{BaseStateWithExtensions, ExtensionType, StateWithExtensions},
    state::Mint,
};
use anchor_spl::token_interface::TokenAccount;

const ROLES: usize = 17;
pub const BUY: [u8; 8] = [225, 247, 80, 30, 213, 179, 132, 136];
pub const SELL: [u8; 8] = [28, 146, 222, 119, 38, 196, 105, 213];
const GLOBAL: Pubkey = pubkey!("4wTV1YmiEkRvAtNtsSGPtUrqRYQMe5SKy2uB4Jjaxnjf");
const FEE_PROGRAM: Pubkey = pubkey!("pfeeUxB6jkeY1Hxd7CsFCAjcbHA9rWtchMGdZ6VojVZ");

// program, actual CPI user, source, destination, Global, base mint, quote mint,
// base token program, quote token program, curve, base vault, quote vault,
// user volume, fee config, buyback ATA, system, event authority.
fn order(buy: bool) -> [usize; ROLES] {
    [
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        1,
        if buy { 3 } else { 2 },
        if buy { 2 } else { 3 },
        12,
        13,
        14,
        15,
        16,
        0,
    ]
}
fn cpi(keys: &[Pubkey; ROLES], buy: bool, amount: u64) -> Instruction {
    let accounts = order(buy)
        .iter()
        .enumerate()
        .map(|(i, role)| AccountMeta {
            pubkey: keys[*role],
            is_signer: i == 8,
            is_writable: matches!(i, 5 | 6 | 7 | 8 | 9 | 10 | 11 | 13),
        })
        .collect();
    let mut data = Vec::with_capacity(25);
    data.extend_from_slice(if buy { &BUY } else { &SELL });
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&1u64.to_le_bytes()); // outer min_return stays enabled
    if buy {
        data.push(0);
    } // OptionBool(false), no synthetic partial fill
    Instruction {
        program_id: pumpfun_program::id(),
        accounts,
        data,
    }
}
fn ata(owner: Pubkey, mint: Pubkey, token: Pubkey) -> Pubkey {
    anchor_spl::associated_token::get_associated_token_address_with_program_id(
        &owner, &mint, &token,
    )
}
fn fee_free_mint(account: &AccountInfo, token: &AccountInfo) -> Result<()> {
    require!(
        token.executable && [anchor_spl::token::ID, anchor_spl::token_2022::ID].contains(token.key),
        ErrorCode::InvalidTokenProgram
    );
    require_keys_eq!(*account.owner, token.key(), ErrorCode::InvalidTokenProgram);
    if token.key() == anchor_spl::token_2022::ID {
        let data = account.try_borrow_data()?;
        let mint = StateWithExtensions::<Mint>::unpack(&data)?;
        require!(
            !mint
                .get_extension_types()?
                .contains(&ExtensionType::TransferFeeConfig),
            ErrorCode::PumpCurveModeUnqualified
        );
    }
    Ok(())
}
fn validate(a: &[AccountInfo], buy: bool) -> Result<()> {
    require!(a.len() == ROLES, ErrorCode::InvalidAccountsLength);
    require_keys_eq!(
        a[0].key(),
        pumpfun_program::id(),
        ErrorCode::InvalidProgramId
    );
    require!(a[0].executable, ErrorCode::InvalidProgramId);
    require_keys_eq!(a[4].key(), GLOBAL, ErrorCode::InvalidHopAccounts);
    require_keys_eq!(
        *a[4].owner,
        pumpfun_program::id(),
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        *a[9].owner,
        pumpfun_program::id(),
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[15].key(),
        anchor_lang::system_program::ID,
        ErrorCode::InvalidProgramId
    );
    let curve = Pubkey::find_program_address(
        &[b"bonding-curve", a[5].key.as_ref()],
        &pumpfun_program::id(),
    )
    .0;
    require_keys_eq!(a[9].key(), curve, ErrorCode::InvalidHopAccounts);
    let quote = {
        let data = a[9].try_borrow_data()?;
        require!(
            data.len() == 206
                && data[..8]
                    == anchor_lang::solana_program::hash::hash(b"account:BondingCurve").to_bytes()
                        [..8],
            ErrorCode::PumpCurveModeUnqualified
        );
        require!(
            data[48] == 0 && data[81] == 0 && data[82] == 0,
            ErrorCode::PumpCurveModeUnqualified
        );
        Pubkey::new_from_array(
            data[83..115]
                .try_into()
                .map_err(|_| ErrorCode::InvalidHopAccounts)?,
        )
    };
    // This guard is deliberately BEFORE parsing an SPL quote account or CPI.
    require!(
        quote != Pubkey::default() && quote != wsol_program::id(),
        ErrorCode::PumpCurveNativeBridgeUnqualified
    );
    require_keys_eq!(a[6].key(), quote, ErrorCode::InvalidTokenMint);
    fee_free_mint(&a[5], &a[7])?;
    fee_free_mint(&a[6], &a[8])?;
    let user = a[1].key();
    require_keys_neq!(user, curve, ErrorCode::InvalidSwapAuthority);
    require_keys_eq!(
        a[10].key(),
        ata(curve, a[5].key(), a[7].key()),
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[11].key(),
        ata(curve, quote, a[8].key()),
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[if buy { 3 } else { 2 }].key(),
        ata(user, a[5].key(), a[7].key()),
        ErrorCode::InvalidTokenAccount
    );
    require_keys_eq!(
        a[if buy { 2 } else { 3 }].key(),
        ata(user, quote, a[8].key()),
        ErrorCode::InvalidTokenAccount
    );
    require_keys_eq!(
        a[12].key(),
        Pubkey::find_program_address(
            &[b"user_volume_accumulator", user.as_ref()],
            &pumpfun_program::id()
        )
        .0,
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[13].key(),
        Pubkey::find_program_address(
            &[b"fee_config", pumpfun_program::id().as_ref()],
            &FEE_PROGRAM
        )
        .0,
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(*a[13].owner, FEE_PROGRAM, ErrorCode::InvalidHopAccounts);
    require_keys_eq!(
        a[16].key(),
        Pubkey::find_program_address(&[b"__event_authority"], &pumpfun_program::id()).0,
        ErrorCode::InvalidHopAccounts
    );
    Ok(())
}
struct RentProcessor;
impl DexProcessor for RentProcessor {
    fn before_invoke(&self, accounts: &[AccountInfo]) -> Result<u64> {
        Ok(accounts[8].lamports())
    }
    fn after_invoke(
        &self,
        accounts: &[AccountInfo],
        _: usize,
        _: Option<&[&[&[u8]]]>,
        before: u64,
    ) -> Result<u64> {
        let user = &accounts[8];
        if user.key() != authority_pda::ID {
            return Ok(0);
        }
        // Only the current call's bounded ancillary lamport debit is repaid.
        // Unrelated authority capital must not fund an otherwise losing route.
        require!(user.lamports() <= before, ErrorCode::InvalidDiffLamports);
        let rent = before - user.lamports();
        require!(
            rent <= crate::SOL_DIFF_LIMIT,
            ErrorCode::InvalidDiffLamports
        );
        if rent > 0 {
            let payer = accounts.last().ok_or(ErrorCode::InvalidAccountsLength)?;
            require!(
                payer.is_signer && payer.key() != user.key(),
                ErrorCode::InvalidSigner
            );
            crate::utils::transfer_sol(payer.clone(), user.clone(), rent, None)?;
        }
        Ok(rent)
    }
}
#[allow(clippy::too_many_arguments)]
pub fn trade<'a>(
    remaining: &'a [AccountInfo<'a>],
    amount: u64,
    offset: &mut usize,
    hops: &mut HopAccounts,
    hop: usize,
    proxy: bool,
    seeds: Option<&[&[&[u8]]]>,
    payer: Option<&AccountInfo<'a>>,
    buy: bool,
) -> Result<u64> {
    let end = offset
        .checked_add(ROLES)
        .ok_or(ErrorCode::InvalidAccountsLength)?;
    let a = remaining
        .get(*offset..end)
        .ok_or(ErrorCode::InvalidAccountsLength)?;
    validate(a, buy)?;
    let mut source = InterfaceAccount::<TokenAccount>::try_from(&a[2])?;
    let mut destination = InterfaceAccount::<TokenAccount>::try_from(&a[3])?;
    require_keys_eq!(
        destination.owner,
        a[1].key(),
        ErrorCode::InvalidSwapAuthority
    );
    before_check(&a[1], &source, destination.key(), hops, hop, proxy, seeds)?;
    let keys = std::array::from_fn(|i| a[i].key());
    let instruction = cpi(&keys, buy, amount);
    let mut infos: Vec<_> = order(buy).iter().map(|i| a[*i].clone()).collect();
    infos.push(if a[1].key() == authority_pda::ID {
        payer.ok_or(ErrorCode::InvalidAccountsLength)?.clone()
    } else {
        a[1].clone()
    });
    invoke_process(
        amount,
        &RentProcessor,
        &infos,
        &mut source,
        &mut destination,
        hops,
        instruction,
        hop,
        offset,
        ROLES,
        proxy,
        seeds,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dex;
    #[test]
    fn append_only_tags_and_exact_v3_privileges() {
        assert_eq!(Dex::PumpMultiHop4.try_to_vec().unwrap(), vec![108]);
        assert_eq!(Dex::PumpCurveBuyV3.try_to_vec().unwrap(), vec![109]);
        assert_eq!(Dex::PumpCurveSellV3.try_to_vec().unwrap(), vec![110]);
        let keys = std::array::from_fn(|_| Pubkey::new_unique());
        for buy in [false, true] {
            let ix = cpi(&keys, buy, 12345);
            assert_eq!(ix.program_id, pumpfun_program::id());
            assert_eq!(ix.data.len(), if buy { 25 } else { 24 });
            assert_eq!(&ix.data[..8], if buy { &BUY } else { &SELL });
            assert_eq!(&ix.data[8..16], &12345u64.to_le_bytes());
            assert_eq!(&ix.data[16..24], &1u64.to_le_bytes());
            for (i, meta) in ix.accounts.iter().enumerate() {
                assert_eq!(meta.pubkey, keys[order(buy)[i]]);
                assert_eq!(meta.is_signer, i == 8);
                assert_eq!(
                    meta.is_writable,
                    matches!(i, 5 | 6 | 7 | 8 | 9 | 10 | 11 | 13)
                );
            }
        }
    }
}
