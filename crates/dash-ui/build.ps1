# Builds the page into dist\. The Windows twin of build.sh.
# Needs: rustup target add wasm32-unknown-unknown
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
function Test-Step($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE). See the lines above." } }
$lock = Get-Content Cargo.lock
$at = [array]::IndexOf($lock, 'name = "wasm-bindgen"')
if ($at -lt 0) { throw 'wasm-bindgen is not in Cargo.lock. Run: cargo generate-lockfile' }
$version = $lock[$at + 1].Split('"')[1]
function Test-Tool($exe) {
  if (-not (Get-Command $exe -ErrorAction SilentlyContinue)) { return $false }
  return ((& $exe --version) -eq "wasm-bindgen $version")
}
$bindgen = if ($env:WASM_BINDGEN) { $env:WASM_BINDGEN } else { 'wasm-bindgen' }
if (-not (Test-Tool $bindgen)) {
  # The tool must match the library exactly, so this copy is kept beside the build.
  $bindgen = Join-Path $PSScriptRoot 'target\tools\bin\wasm-bindgen.exe'
  if (-not (Test-Tool $bindgen)) {
    cargo install wasm-bindgen-cli --version $version --locked --root target\tools
    Test-Step 'cargo install wasm-bindgen-cli'
  }
}
cargo build --release --locked --target wasm32-unknown-unknown --target-dir target
Test-Step 'cargo build'
if (Test-Path dist) { Remove-Item -Recurse -Force dist }
& $bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir dist target\wasm32-unknown-unknown\release\dash-ui.wasm
Test-Step 'wasm-bindgen'
Copy-Item static\* dist\
Get-ChildItem dist
