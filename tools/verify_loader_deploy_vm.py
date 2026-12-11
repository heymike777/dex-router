"""Exercise loader-v3 DeployWithMaxDataLen locally under the mainnet sBPF deployment restriction."""
import argparse
import hashlib
import json
from pathlib import Path
import struct

from solders.account import Account
from solders.instruction import AccountMeta, Instruction
from solders.keypair import Keypair
from solders.litesvm import LiteSVM
from solders.pubkey import Pubkey
from solders.transaction import Transaction
from solders.transaction_metadata import FailedTransactionMetadata

PROGRAM = Pubkey.from_string("5hBgRSt1DVGVxV8m5N6yDFzLimews4KsAyQUxn7BPWqA")
LOADER = Pubkey.from_string("BPFLoaderUpgradeab1e11111111111111111111111")
RESTRICTION = Pubkey.from_string("B8JJXCy5amZyWG9r7EnUYLwzXSXTxG7GZ1qZ1qggo83g")
ACTIVATION_SLOT = 479952000


def verify(elf, expect_v0_refusal):
    features = LiteSVM.mainnet_feature_set()
    features.activate(RESTRICTION, ACTIVATION_SLOT)
    slot = ACTIVATION_SLOT + 1
    vm = LiteSVM().with_feature_set(features)
    vm.warp_to_slot(slot)
    payer = Keypair()
    authority = payer.pubkey()
    buffer = Pubkey.new_unique()
    programdata = Pubkey.find_program_address([bytes(PROGRAM)], LOADER)[0]
    vm.airdrop(authority, 20_000_000_000)
    # Start immediately after the CLI has uploaded the ELF and allocated the empty Program account.
    image = struct.pack("<IB", 1, 1) + bytes(authority) + elf
    vm.set_account(buffer, Account(vm.minimum_balance_for_rent_exemption(len(image)), image, LOADER))
    vm.set_account(PROGRAM, Account(vm.minimum_balance_for_rent_exemption(36), bytes(36), LOADER))
    metas = [
        AccountMeta(authority, True, True), AccountMeta(programdata, False, True),
        AccountMeta(PROGRAM, False, True), AccountMeta(buffer, False, True),
        AccountMeta(Pubkey.from_string("SysvarRent111111111111111111111111111111111"), False, False),
        AccountMeta(Pubkey.from_string("SysvarC1ock11111111111111111111111111111111"), False, False),
        AccountMeta(Pubkey.default(), False, False), AccountMeta(authority, True, False),
    ]
    deploy = Instruction(LOADER, struct.pack("<IQ", 2, len(elf)), metas)
    result = vm.send_transaction(Transaction.new_signed_with_payer(
        [deploy], authority, [payer], vm.latest_blockhash()))
    failed = isinstance(result, FailedTransactionMetadata)
    logs = (result.meta() if failed else result).logs()
    version = struct.unpack_from("<I", elf, 48)[0]
    if expect_v0_refusal:
        assert version == 0 and failed and any("sbpf_version" in log for log in logs), logs
    else:
        assert version == 3 and not failed, logs
        program = vm.get_account(PROGRAM)
        deployed = vm.get_account(programdata)
        assert program.owner == LOADER and program.executable and program.data == struct.pack("<I", 2) + bytes(programdata)
        assert deployed.owner == LOADER and not deployed.executable
        assert deployed.data[:45] == struct.pack("<IQB", 3, slot, 1) + bytes(authority)
        assert deployed.data[45:] == elf
    return dict(program=str(PROGRAM), bytes=len(elf), elf_sha256=hashlib.sha256(elf).hexdigest(),
                sbpf_version=version, feature=str(RESTRICTION), activation_slot=ACTIVATION_SLOT,
                accepted=not failed, logs=logs)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("VM verification requires assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--expect-v0-refusal", action="store_true")
    args = parser.parse_args()
    print(json.dumps(verify(args.elf.read_bytes(), args.expect_v0_refusal), indent=2))
