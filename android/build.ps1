# Monta o APK do BlayLive. Uso: .\android\build.ps1 [-Emulador]
# As ferramentas (JDK, SDK, NDK) ficam em ferramentas-android, fora do repositório.
param([switch]$Emulador, [string]$Versao = '3.0.0', [int]$Numero = 30000)
$raiz = Split-Path $PSScriptRoot; $f = "$raiz\ferramentas-android"; $sdk = "$f\sdk"; $bt = "$sdk\build-tools\36.1.0"; $app = "$PSScriptRoot\app"
$w = "$f\montagem"; Remove-Item $w -Recurse -Force -ErrorAction Ignore; New-Item -ItemType Directory -Force "$w\gen", "$w\classes", "$w\apk", "$w\assets" | Out-Null
$env:JAVA_HOME = "$f\jdk"; $env:Path = "$f\jdk\bin;$HOME\.cargo\bin;$raiz\tools\dlltool\target\release;$env:Path"; $env:CARGO_TARGET_DIR = "$f\alvo"
$ndk = "$sdk\ndk\toolchains\llvm\prebuilt\windows-x86_64\bin"
function Falhou($o) { if ($LASTEXITCODE) { Write-Output "FALHOU: $o"; exit 1 } }
$tipos = @(, @('aarch64', 'arm64-v8a')); if ($Emulador) { $tipos += , @('x86_64', 'x86_64') }
$sep = [char]0x1f
foreach ($t in $tipos) {
    $alvo = "$($t[0])-linux-android"; $nome = $alvo.ToUpper().Replace('-', '_')
    Set-Item "env:CARGO_TARGET_${nome}_LINKER" "$ndk\clang.exe"
    # A parte em C da conexão segura (ring).
    $c = $alvo.Replace('-', '_'); Set-Item "env:CC_$c" "$ndk\clang.exe"; Set-Item "env:AR_$c" "$ndk\llvm-ar.exe"; Set-Item "env:CFLAGS_$c" "--target=${alvo}29"
    $env:CARGO_ENCODED_RUSTFLAGS = "-Clink-arg=--target=${alvo}29${sep}-Clink-arg=-Wl,-z,max-page-size=16384${sep}--remap-path-prefix=$HOME\.cargo=cargo${sep}--remap-path-prefix=$raiz=blaylive${sep}--remap-path-prefix=$HOME=home"
    cargo build --release --manifest-path "$PSScriptRoot\nucleo\Cargo.toml" --target $alvo; Falhou 'motor'
    New-Item -ItemType Directory -Force "$w\apk\lib\$($t[1])" | Out-Null
    Copy-Item "$f\alvo\$alvo\release\libblaylive.so" "$w\apk\lib\$($t[1])"
}
Copy-Item "$app\assets\*" "$w\assets"; Copy-Item "$raiz\assets\Archivo.ttf", "$raiz\servidor\endereco.txt" "$w\assets"
& "$bt\aapt2.exe" compile --dir "$app\res" -o "$w\res.zip"; Falhou 'recursos'
& "$bt\aapt2.exe" link -o "$w\base.apk" -I "$sdk\platforms\android-36\android.jar" --manifest "$app\AndroidManifest.xml" --java "$w\gen" -A "$w\assets" --min-sdk-version 29 --target-sdk-version 36 --version-code $Numero --version-name $Versao "$w\res.zip"; Falhou 'manifesto'
$java = @(Get-ChildItem "$app\java", "$w\gen" -Recurse -Filter *.java | ForEach-Object FullName)
javac -nowarn -encoding UTF-8 -source 17 -target 17 -classpath "$sdk\platforms\android-36\android.jar" -d "$w\classes" $java 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -notmatch '^(warning|Note|nota|aviso)|obsolet|deprecat|warnings?$' }; Falhou 'java'
jar cf "$w\classes.jar" -C "$w\classes" .; Falhou 'jar'
java -cp "$bt\lib\d8.jar" com.android.tools.r8.D8 --release --min-api 29 --lib "$sdk\platforms\android-36\android.jar" --output "$w\apk" "$w\classes.jar"; Falhou 'dex'
Copy-Item "$w\base.apk" "$w\cru.apk"; jar uf "$w\cru.apk" -C "$w\apk" .; Falhou 'juntar'
& "$bt\zipalign.exe" -f -P 16 4 "$w\cru.apk" "$w\alinhado.apk"; Falhou 'alinhar'
# Chave que assina o APK: criada uma vez. Guarde a pasta: sem ela, uma versão nova não atualiza a antiga.
$k = "$f\chave"; if (-not (Test-Path "$k\blaylive.p12")) {
    New-Item -ItemType Directory -Force $k | Out-Null
    $b = [byte[]]::new(24); [Security.Cryptography.RandomNumberGenerator]::Fill($b); [IO.File]::WriteAllText("$k\senha.txt", [Convert]::ToHexString($b))
    keytool -genkeypair -keystore "$k\blaylive.p12" -storetype PKCS12 -alias blaylive -keyalg RSA -keysize 3072 -validity 12000 -dname 'CN=BlayLive' -storepass:file "$k\senha.txt" 2>$null; Falhou 'chave'
}
$apk = if ($Emulador) { "$f\BlayLive-emulador.apk" } else { "$raiz\BlayLive.apk" }
java -jar "$bt\lib\apksigner.jar" sign --ks "$k\blaylive.p12" --ks-pass "file:$k\senha.txt" --out $apk "$w\alinhado.apk"; Falhou 'assinar'
java -jar "$bt\lib\apksigner.jar" verify $apk; Falhou 'conferir assinatura'
"pronto: $apk $([math]::Round((Get-Item $apk).Length / 1MB, 1)) MB"