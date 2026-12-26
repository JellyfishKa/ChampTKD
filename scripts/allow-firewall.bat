@echo off
chcp 65001 >nul
setlocal
echo === ChampTKD: Windows Firewall for trusted hall LAN ===
echo Opens TCP 47831 and 47832 only on Private/Domain and from LocalSubnet.
echo Does not change the default outbound policy or override explicit blocks.
echo.

net session >nul 2>&1
if errorlevel 1 (
  echo Run this file as Administrator.
  pause
  exit /b 1
)

netsh advfirewall firewall delete rule name="ChampTKD LAN (47831)" >nul 2>&1
netsh advfirewall firewall delete rule name="ChampTKD LAN Mats (47831)" >nul 2>&1
netsh advfirewall firewall delete rule name="ChampTKD Phone Remotes (47832)" >nul 2>&1

netsh advfirewall firewall add rule name="ChampTKD LAN (47831)" dir=in action=allow protocol=TCP localport=47831 profile=private,domain remoteip=localsubnet >nul
if errorlevel 1 (
  echo Could not add the TCP 47831 rule.
  pause
  exit /b 1
)
netsh advfirewall firewall add rule name="ChampTKD Phone Remotes (47832)" dir=in action=allow protocol=TCP localport=47832 profile=private,domain remoteip=localsubnet >nul
if errorlevel 1 (
  echo Could not add the TCP 47832 rule.
  pause
  exit /b 1
)
echo Done. Reconnect in ChampTKD on the same trusted LAN.
if /i not "%~1"=="--no-pause" pause
exit /b 0
