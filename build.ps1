# Compila o BlayLive.  Uso:  .\build.ps1 [check|build|release|test]
param([string]$Mode = "release", [Parameter(ValueFromRemainingArguments)]$Rest)
Set-Location $PSScriptRoot
$env:Path = "$HOME\.cargo\bin;$env:Path"
$tool = "$PSScriptRoot\tools\dlltool\target\release"
if (-not (Test-Path "$tool\dlltool.exe")) {
    cargo build --release --manifest-path tools\dlltool\Cargo.toml
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
$env:Path = "$tool;$env:Path"
# Uma peça da conexão segura (ring) é em C. Sem o gcc no PC, serve o clang que já vem nas ferramentas do Android.
$clang = "$PSScriptRoot\ferramentas-android\sdk\ndk\toolchains\llvm\prebuilt\windows-x86_64\bin"
if (-not (Get-Command gcc -ErrorAction Ignore) -and (Test-Path "$clang\clang.exe")) {
    $env:CC_x86_64_pc_windows_gnu = "$clang\clang.exe"
    $env:AR_x86_64_pc_windows_gnu = "$clang\llvm-ar.exe"
    $env:CFLAGS_x86_64_pc_windows_gnu = "--target=x86_64-w64-windows-gnu -ffreestanding -isystem $PSScriptRoot/tools/cinc".Replace("\", "/")
}
switch ($Mode) {
    "release" {
        # Tira do .exe os caminhos desta máquina (que incluem o nome do usuário).
        $sep = [char]0x1f
        $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME\.cargo=cargo${sep}--remap-path-prefix=$PSScriptRoot=blaylive${sep}--remap-path-prefix=$HOME=home"
        cargo build --release @Rest
        if (-not $LASTEXITCODE) {
            # Com o programa aberto, o Windows não deixa sobrescrever, mas deixa mover.
            if (Test-Path BlayLive.exe) { Move-Item BlayLive.exe "target\BlayLive-antigo-$(Get-Date -Format HHmmss).exe" }
            Copy-Item target\release\BlayLive.exe BlayLive.exe -Force
            & tools\icone.ps1 -Exe BlayLive.exe
        }
    }
    default   { cargo $Mode @Rest }
}
exit $LASTEXITCODE
