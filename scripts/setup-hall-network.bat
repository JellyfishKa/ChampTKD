@echo off
chcp 65001 >nul
setlocal
echo === ChampTKD: Hall network ===
echo Use only the trusted tournament LAN. Public network profiles are not opened.
echo.
call "%~dp0allow-firewall.bat" --no-pause
if errorlevel 1 exit /b 1
echo.
ipconfig
echo Mats: TCP 47831. Judge phones: use the QR from ChampTKD.
pause
