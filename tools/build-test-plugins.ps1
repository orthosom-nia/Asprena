# Builds the C test plugins (tests\plugins\testplug.c) used by crates/asprena-app/tests/dllplugins.rs into
# target\testplugins\<variant>\ (each with its own plugin.toml).
$root = (Resolve-Path "$PSScriptRoot\..").Path
$src = "$root\tests\plugins\testplug.c"
$out = "$root\target\testplugins"
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$env:PATH = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"

$variants = @(
    @{ name = 'ok';     define = '/DOVERLAY';       toml = "id = 'test.ok'`nname = 'ok'`nversion = '1'`nabi = 2`ndll = 'testplug.dll'`n" },
    @{ name = 'send';   define = '';         toml = "id = 'test.send'`nname = 'send'`nversion = '1'`nabi = 2`ndll = 'testplug.dll'`ninput_send = true`n" },
    @{ name = 'refuse'; define = '/DREFUSE'; toml = "id = 'test.refuse'`nname = 'refuse'`nversion = '1'`nabi = 2`ndll = 'testplug.dll'`n" },
    @{ name = 'badabi'; define = '';         toml = "id = 'test.badabi'`nname = 'badabi'`nversion = '1'`nabi = 99`ndll = 'testplug.dll'`n" }
)
$newest = (@($src, "$root\docs\asprena_plugin.h", $PSCommandPath) | ForEach-Object { (Get-Item $_).LastWriteTimeUtc } | Measure-Object -Maximum).Maximum
foreach ($v in $variants) {
    $dir = "$out\$($v.name)"
    # Freshly written DLLs load slowly (antivirus scans them), so rebuild only what is stale.
    if ((Test-Path "$dir\testplug.dll") -and (Get-Item "$dir\testplug.dll").LastWriteTimeUtc -gt $newest) { continue }
    New-Item -ItemType Directory -Force $dir | Out-Null
    cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && cl /nologo /W4 /WX /O2 /MT $($v.define) /I`"$root\docs`" /Fo`"$dir\\`" /LD `"$src`" /Fe`"$dir\testplug.dll`" /link /NOLOGO" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "building test plugin $($v.name) failed" }
    [IO.File]::WriteAllText("$dir\plugin.toml", $v.toml)
}
"built test plugins in $out"
