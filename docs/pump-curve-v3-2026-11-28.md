# Pump bonding-curve v3: local non-native adapter, NOT deployed

New appended unit tags 109/110 (`PumpCurveBuyV3`, `PumpCurveSellV3`) use the
current 17-account direct-v3 interface. PumpSwap 104–108 and all legacy tags keep
their previous serialization/dispatch. The disabled old `pumpfun` module remains
disabled. No deployment, wallet access, transport or live authorization occurred.

The adapter accepts only current 206-byte, incomplete, non-Mayhem/non-cashback
curves with a NON-NATIVE quote. It validates the program, Global owner/address,
curve PDA/discriminator, quote mint, mint token programs, curve and user ATAs,
user-volume and fee-config PDAs/owner, and event authority. SPL Token and fee-free
Token-2022 work in both directions. TransferFeeConfig mints reject. The real Pump
program still validates its own state/config and transfer rules. These checks do
not certify support for every Token-2022 extension or arbitrary new layout.

Native SOL/WSOL is explicitly rejected BEFORE SPL quote-account parsing/CPI.
There is no close/reopen of a persistent WSOL source or reuse of the legacy
native adapter. The outer min_return and existing common swap authority, input
debit, hop-continuity, SA-token allowlist and output-delta checks remain. For a
router-PDA user, a bounded ancillary native debit is repaid by the signed payer;
this path is implemented but PDA-user/full-cycle/rent qualification is pending.

The Rust client has a separate unsigned qualification builder for a GENERIC
single-hop swap. Ordinary `ProgramDex` admission still rejects 109/110 and
production `PreparedPool` still rejects curves. It emits no funded route.

Local validation:

- 96 contract unit tests pass; new tags/IDL positions/privileges append unchanged.
- SBF builds offline with platform-tools v1.52. Runtime execution, not the build
  tool's syscall warnings alone, is checked by LiteSVM.
- 468 synthetic non-native cases execute through NEW router + captured public
  Pump/pump-fees/SPL/Token-2022 ELFs in both cold/warm volume modes: 936 successful
  swaps match wallet deltas, reserves, fee buckets, buyback and ancillary rent.
- 566 expected rejections roll back state (payer loses only the VM network fee):
  468 one-unit-too-high OUTER minima, 96 account/mode/extension refusals and two
  USDC-buy portfolio-guard refusals. Exact expected errors are checked.
- Both guard implementations remain unchanged. The positive cases are generic
  single-hop ABI controls, not profitable cycles with a final portfolio check.
  The negative portfolio cases run min_return AND profit_check in one transaction.

Evidence, replay oracle and hashes live in the sibling Rust repository:
`fixtures/pump-curve-router-v3-v1`,
`tools/verify-pump-curve-router-v3.py`,
`tools/validate-pump-curve-router.py`. No old VM/golden receipt is rewritten.
The feature preset is solders 0.29.0 mainnet, not an exact captured bank feature set.

```sh
cargo test --locked --offline -p dex-solana --lib
# Use the installed Solana CLI's cargo-build-sbf, writing to a NEW output folder.
cargo build-sbf --sbf-out-dir NEW_OUTPUT -- --locked --offline
```

Next: VM-qualify native partial-unwrapping/rewrapping with persistent WSOL and
authority balances preserved; prove the PDA-user/ancillary-rent path; then run
full cross-DEX atomic cycles with both guards. Contract upgrade and production
activation stay closed pending those proofs and current user authorization.
