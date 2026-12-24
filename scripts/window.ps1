# Test helper: works the mascot window by the names of its buttons, like a screen reader does.
# It touches only the mascot's own window and never moves the mouse.
#   window.ps1 show                      list what is on the panel
#   window.ps1 click "Wallet"            press a button
#   window.ps1 type "stop"               write in the ask box
#   window.ps1 wait "Yes, do it" 20      wait until something is there
#   window.ps1 shot C:\path\to.png       picture of the mascot window only
param([string]$do, [string]$what, [string]$more)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rt, B; }
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][Win]::SetProcessDPIAware()
$p = Get-Process mascot -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1
if (-not $p) { throw 'The mascot window is not open.' }
$h = $p.MainWindowHandle
$root = [Windows.Automation.AutomationElement]::FromHandle($h)
$all = { $root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) }
$find = { param($name) & $all | Where-Object { $_.Current.Name -eq $name -and $_.Current.IsEnabled } | Select-Object -Last 1 }

switch ($do) {
  'show' { & $all | Where-Object { $_.Current.Name } | ForEach-Object { '{0,-12} {1}' -f $_.Current.ControlType.ProgrammaticName.Replace('ControlType.', ''), $_.Current.Name } }
  'click' {
    $e = & $all | Where-Object { $_.Current.Name -eq $what -and $_.Current.IsEnabled -and $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button } | Select-Object -First 1
    if (-not $e) { throw "There is no button called '$what'." }
    $way = $null
    if ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$way)) { $way.Invoke() }
    else { $e.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle() } # tabs
  }
  'type' {
    $e = & $all | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Edit } | Select-Object -Last 1
    $e.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($what)
  }
  'wait' {
    $end = (Get-Date).AddSeconds([int]$more)
    while (-not (& $find $what)) { if ((Get-Date) -gt $end) { throw "'$what' did not appear." }; Start-Sleep -Milliseconds 150 }
  }
  'shot' {
    $r = New-Object Win+R; [void][Win]::GetWindowRect($h, [ref]$r)
    $b = New-Object Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
    $g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc()
    [void][Win]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
    $b.Save($what); $b.Dispose()
  }
}
