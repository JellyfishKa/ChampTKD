@echo off
chcp 65001 >nul
setlocal

:: Auto-elevate to Administrator if needed
net session >nul 2>&1
if %errorlevel% neq 0 (
    echo Requesting Administrator rights...
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

echo === ChampTKD: Настройка сети зала ===
echo.

echo [1/3] Разрешаем исходящие подключения в брандмауэре Windows (исправляет ошибку 11050)...
powershell -NoProfile -Command "Set-NetFirewallProfile -Profile Domain,Private,Public -DefaultOutboundAction Allow"

echo [2/3] Открываем входящие порты TCP 47831 (ковры) и 47832 (пульты телефонов)...
netsh advfirewall firewall delete rule name="ChampTKD LAN Mats (47831)" >nul 2>&1
netsh advfirewall firewall add rule name="ChampTKD LAN Mats (47831)" dir=in action=allow protocol=TCP localport=47831 profile=any >nul
netsh advfirewall firewall delete rule name="ChampTKD Phone Remotes (47832)" >nul 2>&1
netsh advfirewall firewall add rule name="ChampTKD Phone Remotes (47832)" dir=in action=allow protocol=TCP localport=47832 profile=any >nul

echo [3/3] Активные локальные адреса этого ноутбука:
echo.
powershell -NoProfile -Command "Get-NetAdapter -Physical | Where-Object Status -eq Up | ForEach-Object { $c = Get-NetIPConfiguration -InterfaceIndex $_.ifIndex; foreach ($ip in $c.IPv4Address) { if ($ip.IPAddress -notlike '169.254.*') { Write-Host ('  ' + $_.Name + ' (' + $_.InterfaceDescription + '): ' + $ip.IPAddress) } } }"

echo.
echo Готово! Для подключения ковров используйте IP:47831, для пультов телефонов - QR-код (порт 47832).
pause
