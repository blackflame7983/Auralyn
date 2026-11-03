"""#223の検証を専用Cargo出力と制限した子プロセス環境で実行する。"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

BUILD_ENV = {
    'PATH', 'SYSTEMROOT', 'WINDIR', 'COMSPEC', 'PATHEXT', 'USERPROFILE',
    'HOMEDRIVE', 'HOMEPATH', 'LOCALAPPDATA', 'APPDATA', 'TEMP', 'TMP',
    'PROGRAMFILES', 'PROGRAMFILES(X86)', 'PROGRAMW6432', 'ALLUSERSPROFILE', 'PROGRAMDATA',
    'CARGO_HOME', 'RUSTUP_HOME', 'LIBCLANG_PATH', 'CLANG_PATH', 'VCINSTALLDIR',
    'VSINSTALLDIR', 'VCTOOLSINSTALLDIR', 'WINDOWSSDKDIR', 'WINDOWSSDKVERSION',
    'UNIVERSALCRTSDKDIR', 'UCRTVERSION', 'INCLUDE', 'LIB', 'LIBPATH',
    'WINDOWSLIBPATH', 'NETFXSDKDIR',
}


def msvc_environment(env):
    installer = Path(os.environ.get('ProgramFiles(x86)', 'C:/Program Files (x86)')) / 'Microsoft Visual Studio/Installer/vswhere.exe'
    result = subprocess.run([str(installer), '-latest', '-products', '*', '-property', 'installationPath'],
                            env=env, capture_output=True, check=True)
    installation = result.stdout.decode('utf-8-sig').strip()
    batch = Path(installation) / 'VC/Auxiliary/Build/vcvarsall.bat'
    if not batch.is_file():
        raise RuntimeError('Visual Studio C++ Build Tools were not found.')
    command_processor = env.get('COMSPEC', 'C:/Windows/System32/cmd.exe')
    # setの出力はメモリ内でだけ解析する。初期環境にも資格情報を渡さない。
    command = f'"{command_processor}" /u /d /s /c ""{batch}" amd64 >nul && set"'
    result = subprocess.run(command, env=env, capture_output=True, check=True)
    for line in result.stdout.decode('utf-16-le').splitlines():
        key, separator, value = line.partition('=')
        if separator and (key.upper() in BUILD_ENV or key.upper().startswith(('VSCMD_', 'VCTOOLS', 'WINDOWSSDK', 'UCRT', 'VISUALSTUDIOVERSION'))):
            env[key.upper()] = value
    return env


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sdk', type=Path, help='ASIO SDK root; defaults to CPAL_ASIO_DIR')
    parser.add_argument('--jobs', type=int, default=2)
    parser.add_argument('--input-clock', action='store_true', help='Explicitly enable the input clock correction prototype in the validation build')
    parser.add_argument('--validation-config', type=Path, help='Use isolated test Tauri configuration for test/check/clippy without requiring packaged sidecars')
    parser.add_argument('--target-dir', type=Path, help='Explicit isolated Cargo output directory; preserve existing validation artifacts')
    builds = parser.add_mutually_exclusive_group()
    builds.add_argument('--build-engine-only', action='store_true', help='Build the native PoC engine without replacing normal sidecars')
    builds.add_argument('--build-example', choices=['input_clock_quality'], help='Build the selected offline measurement example')
    builds.add_argument('--build-host-config', type=Path, help='Build isolated debug Host and sidecars with this test-only Tauri config')
    builds.add_argument('--check-without-obs', action='store_true', help='Verify the explicitly disabled OBS capability build')
    builds.add_argument('--checks-only', action='store_true', help='Run clippy and all-target check after already completed tests/example build')
    builds.add_argument('--input-clock-tests-only', action='store_true', help='Run changed input-clock and queue-recovery library tests')
    builds.add_argument('--obs-tests-only', action='store_true', help='Run OBS sender tests and build the shared-memory sender example')
    builds.add_argument('--library-tests-only', action='store_true', help='Run library regression tests without rebuilding executable binaries used by native trials')
    builds.add_argument('--integration-tests-only', action='store_true', help='Run queue and coexistence contracts after native trial executables have stopped')
    builds.add_argument('--format-only', action='store_true', help='Check Rust formatting without compiling')
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    configured = args.sdk or os.environ.get('CPAL_ASIO_DIR')
    if not configured:
        parser.error('Set CPAL_ASIO_DIR to the installed ASIO SDK root.')
    sdk = Path(configured).resolve()
    if not all((sdk / name).is_file() for name in ('host/asiodrivers.h', 'common/asio.h')):
        parser.error('The ASIO SDK root does not contain the required headers.')
    if not 1 <= args.jobs <= 16:
        parser.error('--jobs must be between 1 and 16.')
    # asio-sysがvcvars初期化時に環境全体を表示しても、資格情報を渡さない。
    child_env = {key: value for key, value in os.environ.items() if key.upper() in BUILD_ENV}
    child_env = msvc_environment(child_env)
    target = args.target_dir.resolve() if args.target_dir else root / 'src-tauri/target'
    child_env.update(CPAL_ASIO_DIR=str(sdk), CARGO_TARGET_DIR=str(target),
                     CARGO_BUILD_JOBS=str(args.jobs))
    private_values = [value for key, value in os.environ.items()
                      if re.search(r'(SECRET|TOKEN|API_KEY|PASSWORD|ACCESS_KEY|SIGNING)', key, re.I)
                      and len(value) >= 12]
    commands = [
        ['cargo', 'test', '--locked', '--features', 'obs-bridge-poc', '--lib', '--bins',
         '--test', 'audio_queue_contract', '--test', 'msix_coexistence', '--quiet'],
        ['cargo', 'build', '--locked', '--features', 'obs-bridge-poc', '--example', 'obs_pcm_sender', '--quiet'],
        ['cargo', 'clippy', '--locked', '--all-targets', '--features', 'obs-bridge-poc', '--', '-D', 'warnings'],
        ['cargo', 'check', '--locked', '--all-targets'],
    ]
    if args.checks_only:
        commands = commands[2:]
    if args.input_clock_tests_only:
        commands = [['cargo', 'test', '--locked', '--features', 'obs-bridge-poc', '--lib', name]
                    for name in ['audio_engine::input_clock::tests', 'audio_engine::queue_recovery::tests']]
    if args.obs_tests_only:
        commands = [['cargo', 'test', '--locked', '--features', 'obs-bridge-poc', '--lib', 'audio_engine::obs_bridge::tests'],
                    ['cargo', 'build', '--locked', '--features', 'obs-bridge-poc', '--example', 'obs_pcm_sender']]
    if args.library_tests_only:
        commands = [['cargo', 'test', '--locked', '--features', 'obs-bridge-poc', '--lib', '--quiet']]
    if args.integration_tests_only:
        commands = [['cargo', 'test', '--locked', '--features', 'obs-bridge-poc',
                     '--test', 'audio_queue_contract', '--test', 'msix_coexistence', '--quiet']]
    if args.format_only:
        commands = [['cargo', 'fmt', '--all', '--', '--check']]
    if args.build_engine_only:
        commands = [['cargo', 'build', '--locked', '--features', 'obs-bridge-poc', '--bin', 'audio_engine']]
    if args.build_example:
        commands = [['cargo', 'build', '--locked', '--features', 'obs-bridge-poc', '--example', args.build_example]]
    if args.check_without_obs:
        commands = [['cargo', 'check', '--locked', '--all-targets', '--no-default-features']]
    config_path = args.build_host_config or args.validation_config
    if config_path:
        try:
            config = json.loads(config_path.read_text(encoding='utf-8'))
        except (OSError, ValueError):
            parser.error('Cannot read the isolated Tauri config JSON.')
        if not str(config.get('identifier', '')).startswith('com.auralyn.test.') or not config.get('app', {}).get('appDirectoriesOverride'):
            parser.error('Host validation requires a test identifier and isolated app directories.')
        child_env['TAURI_CONFIG'] = json.dumps(config)
    if args.build_host_config:
        commands = [['cargo', 'build', '--locked', '--features', 'obs-bridge-poc', '--bin', 'AuralynHost', '--bin', 'audio_engine', '--bin', 'plugin_scanner']]
    if args.input_clock:
        for command in commands:
            if '--features' in command:
                index = command.index('--features') + 1
                command[index] += ',input-clock-poc'
            else:
                command.extend(['--features', 'input-clock-poc'])
    log_name = 'no-obs-check.log' if args.check_without_obs else 'host-build.log' if args.build_host_config else 'engine-build.log' if args.build_engine_only else 'rust-validation.log'
    if args.build_example:
        log_name = args.build_example + '-build.log'
    if args.input_clock:
        log_name = 'input-clock-' + log_name
    if args.checks_only:
        log_name = 'checks-only-' + log_name
    if args.input_clock_tests_only:
        log_name = 'scoped-tests-' + log_name
    if args.obs_tests_only:
        log_name = 'obs-sender-validation.log'
    if args.library_tests_only:
        log_name = ('input-clock-' if args.input_clock else '') + 'library-tests-validation.log'
    if args.integration_tests_only:
        log_name = ('input-clock-' if args.input_clock else '') + 'integration-tests-validation.log'
    if args.format_only:
        log_name = 'format-validation.log'
    log_path = root / 'test-results/issue223' / log_name
    log_path.parent.mkdir(parents=True, exist_ok=True)
    with log_path.open('w', encoding='utf-8') as log:
        for command in commands:
            print('RUN', ' '.join(command), flush=True)
            log.write('RUN ' + ' '.join(command) + '\n')
            log.flush()
            child = subprocess.Popen(command, cwd=root / 'src-tauri', env=child_env,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            try:
                for raw in iter(child.stdout.readline, b''):
                    line = raw.decode('utf-8', errors='replace')
                    for value in private_values:
                        line = line.replace(value, '[REDACTED]')
                    sys.stdout.buffer.write(line.encode('utf-8'))
                    sys.stdout.buffer.flush()
                    log.write(line)
                    log.flush()
                code = child.wait()
            except BaseException:
                child.terminate()
                child.wait(timeout=10)
                raise
            print('EXIT', code, flush=True)
            log.write('EXIT ' + str(code) + '\n')
            if code:
                return code
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
