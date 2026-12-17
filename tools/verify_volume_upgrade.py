"""Exercise the volume recovery upgrade on an ephemeral LiteSVM instance."""
import hashlib
import json
import struct
from verify_no_claim_upgrade import (
    ROOT, DATA, LOADER, PROGRAM, RESTRICTION, ACTIVATION_SLOT,
    LiteSVM, Keypair, Pubkey, Transaction, AccountMeta, Account,
    Instruction, FailedTransactionMetadata, probe, upgrade,
)

OLD = 'bfb754964588d4021c02c51945b3a5237ace22ec0cf7f5a36f44cd68b55aa7f1'
NEW = '9c134b642c24f48e7a9f93f508beb09c50a5faf0cff93e4a86fb7ccd968bed13'


def check():
    if not __debug__:
        raise RuntimeError("VM verification requires assertions")
    old = (ROOT / 'sol-guard-v2-20261215/dex_solana.so').read_bytes()
    new = (ROOT / 'volume-recovery-20261217/dex_solana.so').read_bytes()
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

    def run(ix):
        tx = Transaction.new_signed_with_payer([ix], authority, [payer], vm.latest_blockhash())
        result = vm.send_transaction(tx)
        assert not isinstance(result, FailedTransactionMetadata), result.meta().logs()
        vm.expire_blockhash()
        return result.compute_units_consumed()

    install(DATA, header(slot-1) + old)
    install(PROGRAM, struct.pack('<I', 2) + bytes(DATA), True)
    size = 10_240
    ext = Instruction(LOADER, struct.pack('<II', 6, size), [
        AccountMeta(DATA, False, True), AccountMeta(PROGRAM, False, True),
        AccountMeta(Pubkey.default(), False, False), AccountMeta(authority, True, True)])
    extend_cu = run(ext)
    vm.warp_to_slot(slot+1)
    buf = Pubkey.new_unique()
    rent = install(buf, struct.pack('<IB', 1, 1) + bytes(authority) + new)
    balance = vm.get_balance(authority)
    upgrade_cu = run(upgrade(buf, authority))
    assert not vm.get_balance(buf)
    assert vm.get_balance(authority) == balance + rent - 5000
    data = vm.get_account(DATA).data
    assert data == header(slot+1) + new.ljust(len(old)+size, b'\0')
    vm.warp_to_slot(slot+4)
    probe(vm, payer, 101)
    return dict(candidate=NEW, previous=OLD, padding=len(data)-45-len(new),
                vm_payload_sha256=hashlib.sha256(data[45:]).hexdigest(), extend_bytes=size,
                extend_cu=extend_cu, upgrade_cu=upgrade_cu, claim_absent=True,
                authority_preserved=True, buffer_refunded=True, network_sends=0)


if __name__ == '__main__':
    print(json.dumps(check(), indent=2))
