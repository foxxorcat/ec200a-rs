"""Called by test_fota_ab.py under the SDK's Capstone interpreter."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'build'))
import check_image


def audit(dist, name):
    report = (dist / 'check.txt').read_text(encoding='utf-8')
    nm, = [line.partition(':')[2].strip() for line in report.splitlines() if line.startswith('nm  :')]
    symbols = check_image.load_symbols(nm, dist / f'{name}.elf')
    img = check_image.Image((dist / f'{name}.raw.bin').read_bytes(), symbols)
    # Some stubs share a linker section. Require actual ARM call/branch edges
    # reachable from rust_main, not just an address in the nm listing.
    edges = {img.addr(n): check_image.direct_targets(img, ins) for n, ins in img.text_disasm()}
    pending = [img.addr('rust_main')]
    seen = set()
    while pending:
        address = pending.pop()
        if address not in seen:
            seen.add(address)
            pending.extend(edges.get(address, ()))
    called = {n for n, (address, _, _) in symbols.items() if address in seen}
    required = {'ql_uart_open', 'ql_uart_read', 'ql_uart_write', 'ql_uart_get_rx_data_len',
                'ql_usb_get_connect_state', 'ql_rtos_get_systicks', 'ql_dev_get_firmware_version',
                'quectel_nv_fat_read_file', 'quectel_nv_fat_write_file', 'quectel_nv_fat_file_is_exist',
                'ql_fopen', 'ql_fclose', 'ql_fread', 'ql_fwrite', 'ql_stat',
                'ql_fota_image_verify', 'ql_updater_fota_param',
                'enter_download', 'ec200a_sys_reboot', 'ql_power_reset'}
    forbidden = {'ql_fota_init', 'ql_set_download_para', 'ql_get_report_process',
                 'ql_fota_set_public_key', 'ql_remove', 'quectel_nv_fat_delete_file'}
    if required - called or forbidden & called:
        raise ValueError(f'missing calls {required - called}, unexpected calls {forbidden & called}')
    if not any('NV' in key and kind in 'bB' and size >= 2 * 537
               for key, (_, size, kind) in symbols.items()):
        raise ValueError('missing static 512-byte NvStoreV2 workspace')
    print(f'{name} {len(required)} required call targets reachable, static NV workspace PASS')


if __name__ == '__main__':
    audit(Path(sys.argv[1]), sys.argv[2])
