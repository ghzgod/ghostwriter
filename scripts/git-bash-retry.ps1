# Runs a bash script with Git Bash, and runs it again if Git Bash itself
# crashed. On Windows ARM, Git Bash is an x64 program under emulation, and now
# and then it dies with a Windows status code such as 0x80000004 instead of an
# exit code (https://github.com/git-for-windows/git/issues/6368). Only that is
# retried; an exit code the script chose is returned at once.
#   pwsh scripts/git-bash-retry.ps1 <script.sh> [args...]
$bash = Join-Path $env:ProgramFiles 'Git\bin\bash.exe'
$tries = 3
for ($try = 1; ; $try++) {
  & $bash --noprofile --norc @args
  $code = $LASTEXITCODE
  if ($code -ge 0 -or $try -ge $tries) { exit $code }
  Write-Output ("::warning::Git Bash crashed with status 0x{0:X8}; running it again ({1} of {2})" -f $code, ($try + 1), $tries)
}
