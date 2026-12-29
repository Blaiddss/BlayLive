# BlayLive para Android

- `nucleo/`: o motor em Rust. O servidor, o MP4 e a fita dos clipes são os mesmos arquivos do PC (`src/`).
- `app/`: a parte que só o Android sabe fazer, em Java (tela, som, codificador, avisos), e a interface em `assets/index.html`.
- `build.ps1`: junta tudo em um `BlayLive.apk`, sem Gradle.

## Compilar

O script espera as ferramentas na pasta `ferramentas-android`, na raiz do projeto (ela fica fora do repositório):

| Pasta | O que é |
|---|---|
| `jdk` | JDK 21 |
| `sdk` | Android SDK, com `platforms\android-36` e `build-tools\36.1.0` |
| `sdk\ndk` | Android NDK r28c |
| `saida\arm64-v8a\libcloudflared.so` | cloudflared 2026.12.2 para Android |

O cloudflared não tem versão pronta para Android. Compile o [código oficial](https://github.com/cloudflare/cloudflared/releases/tag/2026.12.2) com Go 1.27.5:

```powershell
$env:GOOS = 'android'; $env:GOARCH = 'arm64'; $env:CGO_ENABLED = '1'; $env:GOFLAGS = '-trimpath'
$env:CC = 'CAMINHO_DO_NDK\toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe --target=aarch64-linux-android29'
go build -ldflags '-s -w -checklinkname=0 -X main.Version=2026.12.2 -extldflags=-Wl,-z,max-page-size=16384' -o libcloudflared.so ./cmd/cloudflared
```

Depois:

```powershell
rustup target add aarch64-linux-android
.\android\build.ps1
```

Na primeira vez, o script cria a chave que assina o APK em `ferramentas-android\chave`. Guarde essa pasta e não publique: sem ela, uma versão nova não instala por cima da antiga.

## Publicar

O botão Atualizar do aplicativo lê `docs/android.txt`: a versão e o SHA-256 do APK dela, em uma linha. Publique primeiro o APK no lançamento `android-vVERSÃO` e só depois mude esse arquivo.
