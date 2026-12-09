//! Native Pump buy at hop zero. The signed payer owns the WSOL source and
//! receives Pump output before forwarding only newly purchased tokens.
use super::common::{before_check, post_swap_check};
use crate::{authority_pda, error::ErrorCode, pumpfun_program, utils, wsol_program, HopAccounts};
use anchor_lang::{
    prelude::*,
    solana_program::{
        instruction::Instruction,
        program::{invoke, invoke_signed},
        program_option::COption,
        system_instruction,
    },
};
use anchor_spl::{
    token::{self, spl_token},
    token_interface::TokenAccount,
};

const LENGTH: usize = 19;
const GLOBAL: Pubkey = pubkey!("4wTV1YmiEkRvAtNtsSGPtUrqRYQMe5SKy2uB4Jjaxnjf");
const FEE: Pubkey = pubkey!("pfeeUxB6jkeY1Hxd7CsFCAjcbHA9rWtchMGdZ6VojVZ");
const VOLUME_SIZE: usize = 137;
fn ata(owner: Pubkey, mint: Pubkey) -> Pubkey {
    anchor_spl::associated_token::get_associated_token_address(&owner, &mint)
}

fn clean_token<'a>(
    a: &'a AccountInfo<'a>,
    owner: Pubkey,
    mint: Pubkey,
) -> Result<InterfaceAccount<'a, TokenAccount>> {
    require_keys_eq!(*a.owner, token::ID, ErrorCode::InvalidTokenProgram);
    require_keys_eq!(a.key(), ata(owner, mint), ErrorCode::InvalidTokenAccount);
    let account = InterfaceAccount::<TokenAccount>::try_from(a)?;
    require!(
        account.owner == owner
            && account.mint == mint
            && account.delegate.is_none()
            && account.close_authority.is_none()
            && account.state
                == anchor_spl::token_2022::spl_token_2022::state::AccountState::Initialized,
        ErrorCode::InvalidTokenAccount
    );
    Ok(account)
}

fn check_volume(a: &AccountInfo, user: Pubkey, rent: u64) -> Result<()> {
    require_keys_eq!(*a.owner, pumpfun_program::ID, ErrorCode::InvalidHopAccounts);
    let d = a.try_borrow_data()?;
    require!(
        d.len() == VOLUME_SIZE
            && d[..8] == [86, 255, 112, 14, 102, 53, 154, 250]
            && d[8..40] == user.to_bytes()
            && a.lamports() >= rent,
        ErrorCode::InvalidHopAccounts
    );
    Ok(())
}

#[inline(never)]
fn unwrap_budget<'a>(
    payer: &AccountInfo<'a>,
    source: &AccountInfo<'a>,
    scratch: &AccountInfo<'a>,
    mint: &AccountInfo<'a>,
    program: &AccountInfo<'a>,
    curve: Pubkey,
    amount: u64,
    rent: &Rent,
) -> Result<()> {
    let seeds: &[&[u8]] = &[b"curve_wsol", payer.key.as_ref(), curve.as_ref()];
    let (address, bump) = Pubkey::find_program_address(seeds, &crate::ID);
    require_keys_eq!(scratch.key(), address, ErrorCode::InvalidTokenAccount);
    require!(
        scratch.lamports() == 0
            && scratch.data_is_empty()
            && *scratch.owner == anchor_lang::system_program::ID,
        ErrorCode::InvalidTokenAccount
    );
    let create = system_instruction::create_account(
        payer.key,
        scratch.key,
        rent.minimum_balance(165),
        165,
        &token::ID,
    );
    invoke_signed(
        &create,
        &[payer.clone(), scratch.clone()],
        &[&[seeds[0], seeds[1], seeds[2], &[bump]]],
    )?;
    let init =
        spl_token::instruction::initialize_account3(&token::ID, scratch.key, mint.key, payer.key)?;
    invoke(&init, &[scratch.clone(), mint.clone(), program.clone()])?;
    utils::transfer_token(
        payer.clone(),
        source.clone(),
        scratch.clone(),
        mint.clone(),
        program.clone(),
        amount,
        9,
        None,
    )?;
    utils::close_token_account(
        scratch.clone(),
        payer.clone(),
        payer.clone(),
        program.clone(),
        None,
    )?;
    Ok(())
}

// The first 17 roles match Pump buy_v3. Slot 17 is the route-bound temporary
// WSOL account; 18 is the router-authority ATA consumed by the next hop.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn buy<'a>(
    remaining: &'a [AccountInfo<'a>],
    amount: u64,
    offset: &mut usize,
    hops: &mut HopAccounts,
    hop: usize,
    proxy: bool,
    seeds: Option<&[&[&[u8]]]>,
    payer: Option<&AccountInfo<'a>>,
) -> Result<u64> {
    let end = offset
        .checked_add(LENGTH)
        .ok_or(ErrorCode::InvalidAccountsLength)?;
    let a = remaining
        .get(*offset..end)
        .ok_or(ErrorCode::InvalidAccountsLength)?;
    let user = &a[8];
    require!(
        hop == 0
            && !proxy
            && seeds.is_none()
            && user.is_signer
            && payer.map(|p| p.key) == Some(user.key)
            && *user.owner == anchor_lang::system_program::ID
            && user.data_is_empty(),
        ErrorCode::InvalidSigner
    );
    require_keys_eq!(
        a[16].key(),
        pumpfun_program::ID,
        ErrorCode::InvalidProgramId
    );
    require!(a[16].executable, ErrorCode::InvalidProgramId);
    require_keys_eq!(a[0].key(), GLOBAL, ErrorCode::InvalidHopAccounts);
    require_keys_eq!(
        *a[0].owner,
        pumpfun_program::ID,
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[14].key(),
        anchor_lang::system_program::ID,
        ErrorCode::InvalidProgramId
    );
    require_keys_eq!(a[2].key(), wsol_program::ID, ErrorCode::InvalidTokenMint);
    require!(
        a[3].key() == token::ID
            && a[4].key() == token::ID
            && *a[1].owner == token::ID
            && a[1].key() != a[2].key(),
        ErrorCode::InvalidTokenProgram
    );
    let base = a[1].key();
    let curve =
        Pubkey::find_program_address(&[b"bonding-curve", base.as_ref()], &pumpfun_program::ID).0;
    require_keys_eq!(a[5].key(), curve, ErrorCode::InvalidHopAccounts);
    require_keys_eq!(
        *a[5].owner,
        pumpfun_program::ID,
        ErrorCode::InvalidHopAccounts
    );
    {
        let d = a[5].try_borrow_data()?;
        require!(
            d.len() == 206
                && d[..8]
                    == anchor_lang::solana_program::hash::hash(b"account:BondingCurve").to_bytes()
                        [..8]
                && d[48] == 0
                && d[81] == 0
                && d[82] == 0
                && (d[83..115] == [0; 32] || d[83..115] == wsol_program::ID.to_bytes()),
            ErrorCode::PumpCurveModeUnqualified
        );
    }
    require_keys_eq!(a[6].key(), ata(curve, base), ErrorCode::InvalidHopAccounts);
    require_keys_eq!(
        a[7].key(),
        ata(curve, wsol_program::ID),
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[12].key(),
        Pubkey::find_program_address(&[b"fee_config", pumpfun_program::ID.as_ref()], &FEE).0,
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[15].key(),
        Pubkey::find_program_address(&[b"__event_authority"], &pumpfun_program::ID).0,
        ErrorCode::InvalidHopAccounts
    );
    require_keys_eq!(
        a[11].key(),
        Pubkey::find_program_address(
            &[b"user_volume_accumulator", user.key.as_ref()],
            &pumpfun_program::ID
        )
        .0,
        ErrorCode::InvalidHopAccounts
    );
    require!(
        !a.iter()
            .enumerate()
            .any(|(i, k)| i != 13 && k.key == a[13].key),
        ErrorCode::InvalidHopAccounts
    );
    let mut source = clean_token(&a[10], user.key(), wsol_program::ID)?;
    let mut payer_base = clean_token(&a[9], user.key(), base)?;
    let mut destination = clean_token(&a[18], authority_pda::ID, base)?;
    let COption::Some(reserve) = source.is_native else {
        return err!(ErrorCode::InvalidTokenAccount);
    };
    require!(
        source.amount >= amount && source.amount.checked_add(reserve) == Some(a[10].lamports()),
        ErrorCode::InvalidTokenAccount
    );
    before_check(user, &source, a[18].key(), hops, hop, proxy, seeds)?;
    let rent = Rent::get()?;
    let volume_min = rent.minimum_balance(VOLUME_SIZE);
    let cold = a[11].lamports() == 0
        && a[11].data_is_empty()
        && *a[11].owner == anchor_lang::system_program::ID;
    if !cold {
        check_volume(&a[11], user.key(), volume_min)?;
    }
    let volume_before = a[11].lamports();
    let cost = if cold { volume_min } else { 0 };
    let (native_before, source_before, base_before, dest_before) = (
        user.lamports(),
        source.amount,
        payer_base.amount,
        destination.amount,
    );
    unwrap_budget(user, &a[10], &a[17], &a[2], &a[4], curve, amount, &rent)?;
    require!(
        native_before.checked_add(amount) == Some(user.lamports()),
        ErrorCode::InvalidDiffLamports
    );
    let accounts = a[..17]
        .iter()
        .enumerate()
        .map(|(i, k)| AccountMeta {
            pubkey: k.key(),
            is_signer: i == 8,
            is_writable: matches!(i, 5 | 6 | 7 | 8 | 9 | 10 | 11 | 13),
        })
        .collect();
    let mut data = super::pump_curve_v3::BUY.to_vec();
    data.extend(amount.to_le_bytes());
    data.extend(1u64.to_le_bytes());
    data.push(0);
    invoke(
        &Instruction {
            program_id: pumpfun_program::ID,
            accounts,
            data,
        },
        &a[..17],
    )?;
    check_volume(&a[11], user.key(), volume_min)?;
    require!(
        volume_before.checked_add(cost) == Some(a[11].lamports()),
        ErrorCode::InvalidDiffLamports
    );
    let baseline = native_before
        .checked_sub(cost)
        .ok_or(ErrorCode::CalculationError)?;
    let refund = user
        .lamports()
        .checked_sub(baseline)
        .ok_or(ErrorCode::InvalidDiffLamports)?;
    require!(refund <= amount, ErrorCode::InvalidDiffLamports);
    if refund > 0 {
        utils::transfer_sol(user.clone(), a[10].clone(), refund, None)?;
        utils::sync_wsol_account(a[10].clone(), a[4].clone(), None)?;
    }
    payer_base.reload()?;
    let bought = payer_base
        .amount
        .checked_sub(base_before)
        .ok_or(ErrorCode::CalculationError)?;
    let decimals = InterfaceAccount::<anchor_spl::token_interface::Mint>::try_from(&a[1])?.decimals;
    utils::transfer_token(
        user.clone(),
        a[9].clone(),
        a[18].clone(),
        a[1].clone(),
        a[3].clone(),
        bought,
        decimals,
        None,
    )?;
    require!(
        user.lamports() == baseline && a[17].lamports() == 0,
        ErrorCode::InvalidDiffLamports
    );
    post_swap_check(
        &mut source,
        &mut destination,
        hops,
        LENGTH,
        offset,
        amount,
        source_before,
        dest_before,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dex;

    #[test]
    fn native_buy_appends_to_the_compact_abi() {
        for (dex, tag) in [
            (Dex::PumpCurveBuyV3, 109),
            (Dex::PumpCurveSellV3, 110),
            (Dex::PumpCurveNativeBuyV3, 111),
        ] {
            assert_eq!(dex.try_to_vec().unwrap(), vec![tag]);
        }
    }
}
