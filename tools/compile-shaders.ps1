# Compiles Asprena's HLSL shaders to DXBC bytecode that the exe embeds
# (include_bytes!), so nothing is compiled when Asprena starts.
#
# Run on Windows from the repository root, after changing any shaders\*.hlsl:
#   powershell -ExecutionPolicy Bypass -File tools\compile-shaders.ps1
# Then commit the shaders\bin folder next to each changed source. Sources that
# are not in this tree are skipped.
#
# Uses d3dcompiler_47.dll from System32 (present on every Windows 10/11), the same
# compiler and flags (0 = default optimisation) that Asprena used at runtime before,
# so no Windows SDK is needed. Each compiled .hlsl is also copied into bin\; build.rs
# compares it with the source and stops the build when they differ.

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LdFxc {
    [DllImport("d3dcompiler_47.dll", CallingConvention = CallingConvention.StdCall)]
    static extern int D3DCompile(byte[] src, UIntPtr len, string name, IntPtr defines,
        IntPtr include, string entry, string target, uint flags1, uint flags2,
        out IntPtr code, out IntPtr errors);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    delegate IntPtr GetPtr(IntPtr self);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    delegate UIntPtr GetSize(IntPtr self);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    delegate uint Release(IntPtr self);

    // ID3DBlob vtable: QueryInterface, AddRef, Release, GetBufferPointer, GetBufferSize.
    static byte[] Bytes(IntPtr blob) {
        IntPtr vt = Marshal.ReadIntPtr(blob);
        var ptr = (GetPtr)Marshal.GetDelegateForFunctionPointer(Marshal.ReadIntPtr(vt, 3 * IntPtr.Size), typeof(GetPtr));
        var size = (GetSize)Marshal.GetDelegateForFunctionPointer(Marshal.ReadIntPtr(vt, 4 * IntPtr.Size), typeof(GetSize));
        var rel = (Release)Marshal.GetDelegateForFunctionPointer(Marshal.ReadIntPtr(vt, 2 * IntPtr.Size), typeof(Release));
        var n = (int)size(blob).ToUInt64();
        var b = new byte[n];
        Marshal.Copy(ptr(blob), b, 0, n);
        rel(blob);
        return b;
    }

    public static byte[] Compile(byte[] src, string name, string entry, string target) {
        IntPtr code, errors;
        int hr = D3DCompile(src, (UIntPtr)src.Length, name, IntPtr.Zero, IntPtr.Zero,
            entry, target, 0, 0, out code, out errors);
        string msg = errors != IntPtr.Zero ? System.Text.Encoding.UTF8.GetString(Bytes(errors)) : "";
        if (hr < 0 || code == IntPtr.Zero)
            throw new Exception(name + " " + entry + ": 0x" + hr.ToString("X8") + " " + msg);
        return Bytes(code);
    }
}
"@

# Source (relative to the repo root), entry point, target, output file in that folder's bin\.
$shaders = @(
    @("crates\asprena-app\shaders\ui_vs.hlsl", "vs_main", "vs_5_0", "ui_vs.dxbc"),
    @("crates\asprena-app\shaders\quad.hlsl", "vs_quad", "vs_5_0", "quad_vs.dxbc"),
    @("crates\asprena-app\shaders\bg_ps.hlsl", "ps_bg", "ps_5_0", "bg_ps.dxbc"),
    @("crates\asprena-app\shaders\bg_ps.hlsl", "ps_bg_plain", "ps_5_0", "bg_ps_plain.dxbc"),
    @("crates\asprena-app\shaders\quad.hlsl", "ps_quad", "ps_5_0", "quad_ps.dxbc"),
    @("stdplugins\postfx\shaders\postfx.hlsl", "vs", "vs_5_0", "postfx_vs.dxbc"),
    @("stdplugins\postfx\shaders\postfx.hlsl", "ps", "ps_5_0", "postfx_ps.dxbc")
)

foreach ($s in $shaders) {
    $src = Join-Path $root $s[0]
    if (-not (Test-Path $src)) { Write-Host "a listed shader source is not in this tree, skipped"; continue }
    $bin = Join-Path (Split-Path -Parent $src) "bin"
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    # Compile the LF form, so a CRLF checkout gives the same bytecode.
    $text = [IO.File]::ReadAllText($src).Replace("`r`n", "`n")
    $bytes = [Text.Encoding]::UTF8.GetBytes($text)
    $code = [LdFxc]::Compile($bytes, (Split-Path -Leaf $src), $s[1], $s[2])
    [IO.File]::WriteAllBytes((Join-Path $bin $s[3]), $code)
    [IO.File]::WriteAllText((Join-Path $bin (Split-Path -Leaf $src)), $text, (New-Object Text.UTF8Encoding($false)))
    Write-Host ("{0} {1} -> {2} ({3} bytes)" -f $s[0], $s[1], $s[3], $code.Length)
}
