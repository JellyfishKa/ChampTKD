@echo off
chcp 65001 >nul
setlocal

net session >nul 2>&1
if %errorlevel% neq 0 (
    echo Requesting Administrator rights...
    set "CHAMPTKD_SCRIPT=%~f0"
    powershell -NoProfile -Command "Start-Process -FilePath $env:CHAMPTKD_SCRIPT -Verb RunAs"
    exit /b
)

echo ========================================================================
echo   ChampTKD - Setup Windows Firewall for offline hall Wi-Fi
echo ========================================================================
echo.

echo [1/4] Allowing outbound traffic (fixes error 11050)...
powershell -NoProfile -Command "Set-NetFirewallProfile -Profile Domain,Private,Public -DefaultOutboundAction Allow"
if %errorlevel% neq 0 (
    echo [ERROR] Failed to set DefaultOutboundAction Allow.
    pause
    exit /b 1
)

echo [2/4] Removing any inbound Block rules for ChampTKD...
powershell -NoProfile -Command "Get-NetFirewallRule -Direction Inbound -Action Block -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -match 'champtkd' } | Remove-NetFirewallRule -ErrorAction SilentlyContinue"

echo [3/4] Opening inbound TCP ports 47831 (mats) and 47832 (judge phones) on all profiles...
netsh advfirewall firewall delete rule name="ChampTKD LAN (47831)" >nul 2>&1
netsh advfirewall firewall delete rule name="ChampTKD LAN Mats (47831)" >nul 2>&1
netsh advfirewall firewall delete rule name="ChampTKD Phone Remotes (47832)" >nul 2>&1

netsh advfirewall firewall add rule name="ChampTKD LAN (47831)" dir=in action=allow protocol=TCP localport=47831 profile=any
if %errorlevel% neq 0 (
    echo [ERROR] Failed to add firewall rule for TCP 47831.
    pause
    exit /b 1
)

netsh advfirewall firewall add rule name="ChampTKD Phone Remotes (47832)" dir=in action=allow protocol=TCP localport=47832 profile=any
if %errorlevel% neq 0 (
    echo [ERROR] Failed to add firewall rule for TCP 47832.
    pause
    exit /b 1
)

echo [4/4] Active IPv4 addresses on this laptop:
echo.
powershell -NoProfile -Command "Get-NetAdapter | Where-Object Status -eq Up | ForEach-Object { $c = Get-NetIPConfiguration -InterfaceIndex $_.ifIndex; foreach ($ip in $c.IPv4Address) { if ($ip.AddressState -eq 'Preferred' -and $ip.IPAddress -notlike '169.254.*') { Write-Host ('  ' + $_.Name + ' (' + $_.InterfaceDescription + '): ' + $ip.IPAddress) } } }"

echo.
echo [DONE] Ports 47831 and 47832 are open on all profiles (including Public).
echo Connect mats to IP:47831 and phones via QR code (port 47832).
pause
