"""Offline loader upgrade, authority preservation and retired dispatch regression."""
from verify_loader_deploy_vm import (PROGRAM, LOADER, RESTRICTION, ACTIVATION_SLOT,
    LiteSVM, Keypair, Pubkey, Transaction, AccountMeta, Account, Instruction,
    FailedTransactionMetadata, Path, json, struct, hashlib)

ROOT = Path(__file__).resolve().parents[1] / 'artifacts'
PREVIOUS = ROOT / 'mainnet-router-sbpfv3-20261211'
RELEASE = ROOT / 'router-no-claim-20261213'
OLD = '36abe079f7eae9dce4a2993d82838b09614a26aa9f076117f4fc2fff790aa4ba'
NEW = '82afb4a403e336f55d8f674405c656a1a0cc0e3ca14564d551ff15436642a368'
DATA = Pubkey.find_program_address([bytes(PROGRAM)], LOADER)[0]
RENT = Pubkey.from_string('SysvarRent111111111111111111111111111111111')
CLOCK = Pubkey.from_string('SysvarC1ock11111111111111111111111111111111')


def upgrade(buffer, authority):
    return Instruction(LOADER, struct.pack('<I', 3), [
        AccountMeta(DATA, False, True), AccountMeta(PROGRAM, False, True),
        AccountMeta(buffer, False, True), AccountMeta(authority, False, True),
        AccountMeta(RENT, False, False), AccountMeta(CLOCK, False, False),
        AccountMeta(authority, True, False)])


def probe(vm, signer, code):
    ix = Instruction(PROGRAM, hashlib.sha256(b'global:claim').digest()[:8], [])
    result = vm.send_transaction(Transaction.new_signed_with_payer(
        [ix], signer.pubkey(), [signer], vm.latest_blockhash()))
    assert isinstance(result, FailedTransactionMetadata)
    logs = result.meta().logs()
    assert any(f'Error Number: {code}.' in line for line in logs), logs
    assert ('Program log: Instruction: Claim' in logs) == (code == 3005)
    return code


def check():
    old, new = [(p / 'dex_solana.so').read_bytes() for p in (PREVIOUS, RELEASE)]
    assert hashlib.sha256(old).hexdigest() == OLD
    assert hashlib.sha256(new).hexdigest() == NEW
    features = LiteSVM.mainnet_feature_set()
    features.activate(RESTRICTION, ACTIVATION_SLOT)
    vm = LiteSVM().with_feature_set(features)
    slot = ACTIVATION_SLOT + 500
    vm.warp_to_slot(slot)
    payer = Keypair()
    authority = payer.pubkey()
    vm.airdrop(authority, 20_000_000_000)
    def install(addr, payload, executable=False):
        rent = vm.minimum_balance_for_rent_exemption(len(payload))
        vm.set_account(addr, Account(rent, payload, LOADER, executable))
        return rent
    def header(s):
        return struct.pack('<IQB', 3, s, 1) + bytes(authority)
    install(DATA, header(slot-1) + old)
    install(PROGRAM, struct.pack('<I', 2) + bytes(DATA), True)
    before = probe(vm, payer, 3005)
    buffer = Pubkey.new_unique()
    rent = install(buffer, struct.pack('<IB', 1, 1) + bytes(authority) + new)
    balance = vm.get_balance(authority)
    result = vm.send_transaction(Transaction.new_signed_with_payer(
        [upgrade(buffer, authority)], authority, [payer], vm.latest_blockhash()))
    assert not isinstance(result, FailedTransactionMetadata), result
    assert not vm.get_balance(buffer)
    assert vm.get_balance(authority) == balance + rent - 5000
    data = vm.get_account(DATA).data
    assert data == header(slot) + new.ljust(len(old), b'\0')
    vm.warp_to_slot(slot+2)
    vm.expire_blockhash()
    after = probe(vm, payer, 101)
    return dict(program=str(PROGRAM), previous_sha256=OLD, sha256=NEW,
                claim_before=before, claim_after=after, padding=len(old)-len(new),
                buffer_refunded=True, authority_unchanged=True, network_sends=0)


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('Assertions required')
    print(json.dumps(check(), indent=2))
