# Logos do BlayLive. Tudo (ícone do .exe, da janela, da barra lateral e do player) sai daqui.
#   -Logo 1..5   escolhe a logo e gera os arquivos em assets\ (depois rode .\build.ps1)
#   -Mostra x.png  desenha as cinco lado a lado
#   -Exe caminho   grava ícone, versão e manifesto em um .exe (o build.ps1 já faz isso)
param([int]$Logo, [string]$Mostra, [string]$Exe)
$assets = Join-Path $PSScriptRoot "..\assets"
$ico = Join-Path $assets "blaylive.ico"

# Bloco do formato VERSIONINFO: cabeçalho, nome, valor e filhos, alinhados em 4 bytes.
function Get-VersionBlock([string]$key, [byte[]]$value, [int]$valueLen, [int]$text, $children) {
    $o = [Collections.Generic.List[byte]]::new([byte[]]::new(6))
    $o.AddRange([Text.Encoding]::Unicode.GetBytes("$key`0"))
    foreach ($part in @(, $value) + @($children)) {
        if (-not $part) { continue }
        while ($o.Count % 4) { $o.Add(0) }
        $o.AddRange([byte[]]$part)
    }
    $r = $o.ToArray()
    [BitConverter]::GetBytes([uint16]$r.Length).CopyTo($r, 0)
    [BitConverter]::GetBytes([uint16]$valueLen).CopyTo($r, 2)
    [BitConverter]::GetBytes([uint16]$text).CopyTo($r, 4)
    , $r
}

function Get-VersionInfo($ver, $strings) {
    $n = [uint32]($ver[0] * 65536 + $ver[1]), [uint32]($ver[2] * 65536)
    $fixed = [byte[]](@([uint32]4277077181, [uint32]65536, $n[0], $n[1], $n[0], $n[1], [uint32]63, [uint32]0, [uint32]262148, [uint32]1, [uint32]0, [uint32]0, [uint32]0) |
        ForEach-Object { [BitConverter]::GetBytes([uint32]$_) })
    $items = @(foreach ($k in $strings.Keys) {
        , (Get-VersionBlock $k ([Text.Encoding]::Unicode.GetBytes("$($strings[$k])`0")) ($strings[$k].Length + 1) 1 @())
    })
    $table = Get-VersionBlock '041604B0' $null 0 1 $items      # português do Brasil, Unicode
    $sfi = Get-VersionBlock 'StringFileInfo' $null 0 1 @(, $table)
    $lang = Get-VersionBlock 'Translation' ([byte[]](0x16, 0x04, 0xB0, 0x04)) 4 0 @()
    $vfi = Get-VersionBlock 'VarFileInfo' $null 0 1 @(, $lang)
    , (Get-VersionBlock 'VS_VERSION_INFO' $fixed 52 0 @($sfi, $vfi))
}
# Polígono com cantos redondos, como caminho SVG.
function Get-Round($pts, $r) {
    $n = $pts.Count; $s = ''
    for ($i = 0; $i -lt $n; $i++) {
        $p = $pts[$i]; $a = $pts[($i + $n - 1) % $n]; $b = $pts[($i + 1) % $n]
        $q = foreach ($o in $a, $b) {
            $dx = $o[0] - $p[0]; $dy = $o[1] - $p[1]; $l = [Math]::Sqrt($dx * $dx + $dy * $dy)
            , @(($p[0] + $dx / $l * $r), ($p[1] + $dy / $l * $r))
        }
        $c = foreach ($k in $q) { , @(($k[0] + ($p[0] - $k[0]) * 0.62), ($k[1] + ($p[1] - $k[1]) * 0.62)) }
        $s += [string]::Format([cultureinfo]::InvariantCulture, '{0} {1:0.##} {2:0.##} C {3:0.##} {4:0.##} {5:0.##} {6:0.##} {7:0.##} {8:0.##} ',
            $(if ($i) { 'L' } else { 'M' }), $q[0][0], $q[0][1], $c[0][0], $c[0][1], $c[1][0], $c[1][1], $q[1][0], $q[1][1])
    }
    $s + 'Z'
}

# Desenhos em uma grade de 100 x 100. d = caminho; w = espessura (0 = preenchido); c = cor ("a>b" = degradê).
$logos = @(
    @{ Nome = 'B Play'; Itens = @(
            @{ c = '#f4f4f5'; w = 0; d = 'M 24 8 L 54 8 C 72 8 82 18 82 31 C 82 39 78 45 72 49 C 81 53 87 60 87 70 C 87 84 76 92 58 92 L 24 92 C 17 92 13 88 13 81 L 13 19 C 13 12 17 8 24 8 Z ' + (Get-Round @(@(35, 28), @(69, 50), @(35, 72)) 7) }) }
    @{ Nome = 'Eco'; Itens = @(
            @{ c = '#5c5c61'; w = 10; d = 'M 74 33 L 93 50 L 74 67' }
            @{ c = '#a3a3a9'; w = 10; d = 'M 48 23 L 73 50 L 48 77' }
            @{ c = '#f4f4f5'; w = 0; d = (Get-Round @(@(5, 16), @(53, 50), @(5, 84)) 10) }) }
    @{ Nome = 'Janela'; Itens = @(
            @{ c = '#f4f4f5'; w = 9; d = 'M 64 17 L 27 17 C 17 17 10 24 10 34 L 10 67 C 10 77 17 84 27 84 L 73 84 C 83 84 90 77 90 67 L 90 45' }
            @{ c = '#f4f4f5'; w = 0; d = (Get-Round @(@(37, 31), @(69, 51), @(37, 71)) 6) }
            @{ c = '#ff4438'; w = 0; d = 'M 97 22 C 97 28.6 91.6 34 85 34 C 78.4 34 73 28.6 73 22 C 73 15.4 78.4 10 85 10 C 91.6 10 97 15.4 97 22 Z' }) }
    @{ Nome = 'Linha'; Itens = @(
            @{ c = '#f4f4f5'; w = 13; d = 'M 42 48 L 60 48 C 88 48 88 86 60 86 L 20 86 L 20 14 L 54 14 C 76 14 80 34 66 43' }) }
    @{ Nome = 'Eclipse'; Itens = @(
            @{ c = '#ffffff>#4a4a4f'; w = 0; d = 'M 94 50 C 94 74.3 74.3 94 50 94 C 25.7 94 6 74.3 6 50 C 6 25.7 25.7 6 50 6 C 74.3 6 94 25.7 94 50 Z ' + (Get-Round @(@(38, 27), @(74, 50), @(38, 73)) 7) }) }
)

Add-Type -AssemblyName System.Drawing
function Get-Path($d) {
    $g = [Drawing.Drawing2D.GraphicsPath]::new()
    $x = $d.Trim() -split '\s+'; $i = 0; $at = $null
    $num = { [float]::Parse($x[$i], [cultureinfo]::InvariantCulture) }
    while ($i -lt $x.Count) {
        $cmd = $x[$i]; $i++
        if ($cmd -eq 'Z') { $g.CloseFigure(); continue }
        $pts = for ($k = 0; $k -lt $(if ($cmd -eq 'C') { 3 } else { 1 }); $k++) {
            $a = & $num; $i++; $b = & $num; $i++; [Drawing.PointF]::new($a, $b)
        }
        switch ($cmd) {
            'M' { $g.StartFigure(); $at = $pts }
            'L' { $g.AddLine($at, $pts); $at = $pts }
            'C' { $g.AddBezier($at, $pts[0], $pts[1], $pts[2]); $at = $pts[2] }
        }
    }
    , $g
}
function Add-Mark($g, $logo, $x, $y, $s) {
    $old = $g.Transform
    $g.TranslateTransform($x, $y); $g.ScaleTransform($s / 100, $s / 100)
    foreach ($it in $logo.Itens) {
        $path = Get-Path $it.d
        $c = $it.c -split '>' | ForEach-Object { [Drawing.ColorTranslator]::FromHtml($_) }
        $brush = if (@($c).Count -gt 1) { [Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.PointF]::new(12, 0), [Drawing.PointF]::new(88, 100), $c[0], $c[1]) } else { [Drawing.SolidBrush]::new($c) }
        if ($it.w) {
            $pen = [Drawing.Pen]::new($brush, $it.w); $pen.StartCap = $pen.EndCap = $pen.LineJoin = 'Round'
            $g.DrawPath($pen, $path)
        } else { $g.FillPath($brush, $path) }
    }
    $g.Transform = $old
}
function Add-Card($g, $x, $y, $n) {
    $m = $n * 0.015; $r = $n * 0.46; $w = $n - 2 * $m
    $card = [Drawing.Drawing2D.GraphicsPath]::new()
    $card.AddArc($x + $m, $y + $m, $r, $r, 180, 90); $card.AddArc($x + $m + $w - $r, $y + $m, $r, $r, 270, 90)
    $card.AddArc($x + $m + $w - $r, $y + $m + $w - $r, $r, $r, 0, 90); $card.AddArc($x + $m, $y + $m + $w - $r, $r, $r, 90, 90)
    $card.CloseFigure()
    $fill = [Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.PointF]::new($x, $y), [Drawing.PointF]::new($x + $n * 0.6, $y + $n), [Drawing.Color]::FromArgb(58, 58, 61), [Drawing.Color]::FromArgb(7, 7, 8))
    $fill.WrapMode = 'TileFlipXY'
    $g.FillPath($fill, $card)
}
function New-Image($w, $h, [scriptblock]$draw) {
    $bmp = [Drawing.Bitmap]::new([int]$w, [int]$h); $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
    & $draw $g; $g.Dispose()
    $ms = [IO.MemoryStream]::new(); $bmp.Save($ms, 'Png'); $bmp.Dispose()
    , $ms.ToArray()
}

if ($Mostra) {
    $png = New-Image 1300 330 {
        param($g)
        $g.Clear([Drawing.Color]::FromArgb(5, 5, 5)); $g.TextRenderingHint = 'AntiAliasGridFit'
        for ($i = 0; $i -lt 5; $i++) {
            $x = 40 + 250 * $i; $l = $logos[$i]
            Add-Card $g $x 30 180; Add-Mark $g $l ($x + 42) 72 96
            Add-Card $g $x 235 48; Add-Mark $g $l ($x + 11) 246 26
            Add-Card $g ($x + 60) 251 32; Add-Mark $g $l ($x + 67.5) 258.5 17
            $g.DrawString("$($i + 1). $($l.Nome)", [Drawing.Font]::new('Segoe UI Semibold', 15), [Drawing.Brushes]::White, $x + 100, 252)
        }
    }
    [IO.File]::WriteAllBytes($Mostra, $png)
}

if ($Logo) {
    $l = $logos[$Logo - 1]
    $pngs = foreach ($n in 256, 64, 48, 32, 16) {
        $k = if ($n -le 32) { 0.64 } else { 0.56 } # miúdo: marca maior, para continuar legível
        $data = New-Image $n $n { param($g) Add-Card $g 0 0 $n; Add-Mark $g $l ($n * (1 - $k) / 2) ($n * (1 - $k) / 2) ($n * $k) }
        [pscustomobject]@{ N = $n; Data = $data }
    }
    $out = [IO.MemoryStream]::new(); $w = [IO.BinaryWriter]::new($out)
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$pngs.Count)
    $pos = 6 + 16 * $pngs.Count
    foreach ($p in $pngs) {
        $w.Write([byte]($p.N % 256)); $w.Write([byte]($p.N % 256)); $w.Write([uint16]0)
        $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$p.Data.Length); $w.Write([uint32]$pos)
        $pos += $p.Data.Length
    }
    foreach ($p in $pngs) { $w.Write([byte[]]$p.Data) }
    [IO.File]::WriteAllBytes($ico, $out.ToArray())
    [IO.File]::WriteAllBytes("$assets\icone.png", $pngs[1].Data)
    [IO.File]::WriteAllBytes("$assets\marca.png", (New-Image 256 256 { param($g) Add-Mark $g $l 0 0 256 }))
    $body = -join ($l.Itens | ForEach-Object {
        $c = $_.c -split '>'
        $paint = if ($c.Count -gt 1) { "<linearGradient id='g' x1='.1' y1='0' x2='.9' y2='1'><stop stop-color='$($c[0])'/><stop offset='1' stop-color='$($c[1])'/></linearGradient>" } else { '' }
        $ref = if ($paint) { 'url(#g)' } else { $c[0] }
        if ($_.w) { "$paint<path d='$($_.d)' fill='none' stroke='$ref' stroke-width='$($_.w)' stroke-linecap='round' stroke-linejoin='round'/>" }
        else { "$paint<path d='$($_.d)' fill='$ref' fill-rule='evenodd'/>" }
    })
    [IO.File]::WriteAllText("$assets\marca.svg", "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>$body</svg>")
    "logo $Logo ($($l.Nome)) aplicada"
}
if ($Exe) {
    Add-Type -Namespace Win -Name Res -MemberDefinition @'
[DllImport("kernel32", SetLastError=true, CharSet=CharSet.Unicode)] public static extern IntPtr BeginUpdateResourceW(string f, bool del);
[DllImport("kernel32", SetLastError=true)] public static extern bool UpdateResourceW(IntPtr h, IntPtr type, IntPtr name, ushort lang, byte[] data, int size);
[DllImport("kernel32", SetLastError=true)] public static extern bool EndUpdateResourceW(IntPtr h, bool discard);
'@
    $b = [IO.File]::ReadAllBytes($ico)
    $n = [BitConverter]::ToUInt16($b, 4)
    $h = [Win.Res]::BeginUpdateResourceW((Resolve-Path $Exe).Path, $false)
    if ($h -eq [IntPtr]::Zero) { throw "não consegui abrir $Exe para gravar o ícone" }
    $group = [Collections.Generic.List[byte]]::new([byte[]]$b[0..5])
    $ok = $true
    for ($i = 0; $i -lt $n; $i++) {
        $e = 6 + 16 * $i
        $len = [BitConverter]::ToInt32($b, $e + 8); $off = [BitConverter]::ToInt32($b, $e + 12)
        $group.AddRange([byte[]]$b[$e..($e + 11)]); $group.AddRange([BitConverter]::GetBytes([uint16]($i + 1)))
        $img = [byte[]]::new($len); [Array]::Copy($b, $off, $img, 0, $len)
        $ok = $ok -and [Win.Res]::UpdateResourceW($h, [IntPtr]3, [IntPtr]($i + 1), 0, $img, $len)
    }
    $gd = $group.ToArray()
    $ok = $ok -and [Win.Res]::UpdateResourceW($h, [IntPtr]14, [IntPtr]1, 0, $gd, $gd.Length)
    # Identificação do programa (Propriedades > Detalhes) e manifesto.
    $v = [regex]::Match([IO.File]::ReadAllText((Join-Path $PSScriptRoot "..\Cargo.toml")), '(?m)^version = "(\d+)\.(\d+)\.(\d+)"')
    $ver = 1..3 | ForEach-Object { [uint16]$v.Groups[$_].Value }
    $info = Get-VersionInfo $ver ([ordered]@{
        CompanyName = 'Blaiddss'; FileDescription = 'BlayLive'; FileVersion = "$($ver -join '.').0"; InternalName = 'BlayLive'
        LegalCopyright = 'Copyright (c) 2026 BlayLive. Licença MIT.'; OriginalFilename = 'BlayLive.exe'
        ProductName = 'BlayLive'; ProductVersion = "$($ver -join '.').0"; Comments = 'https://github.com/Blaiddss/BlayLive'
    })
    $ok = $ok -and [Win.Res]::UpdateResourceW($h, [IntPtr]16, [IntPtr]1, 0, $info, $info.Length)
    $man = [Text.Encoding]::UTF8.GetBytes(@"
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Blaiddss.BlayLive" version="$($ver -join '.').0" processorArchitecture="amd64"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness></windowsSettings></application>
</assembly>
"@)
    $ok = $ok -and [Win.Res]::UpdateResourceW($h, [IntPtr]24, [IntPtr]1, 0, $man, $man.Length)
    if (-not [Win.Res]::EndUpdateResourceW($h, -not $ok) -or -not $ok) { throw "falha ao gravar o ícone" }
}
