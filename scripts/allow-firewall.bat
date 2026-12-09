@echo off
chcp 65001 >nul
echo ========================================================================
echo   ChampTKD - Открытие портов в Брандмауэре Windows (47831 и 47832)
echo   Powered by / Developed by Sergej "JellyfishKa" Maklakov
echo ========================================================================
echo.
echo Этот скрипт разрешает подключения в локальной сети (без интернета):
echo   - TCP порт 47831 : синхронизация секретариата и ковров
echo   - TCP порт 47832 : судейские пульты на телефонах (QR / Wi-Fi)
echo.

net session >nul 2>&1
if %errorlevel% neq 0 (
    echo [!] Запустите этот файл от имени администратора:
    echo     правой кнопкой мыши по файлу -^> "Запуск от имени администратора".
    echo.
    pause
    exit /b 1
)

netsh advfirewall firewall delete rule name="ChampTKD LAN (47831)" >nul 2>&1
netsh advfirewall firewall delete rule name="ChampTKD Phone Remotes (47832)" >nul 2>&1

netsh advfirewall firewall add rule name="ChampTKD LAN (47831)" dir=in action=allow protocol=TCP localport=47831 profile=private,domain remoteip=localsubnet >nul
if %errorlevel% neq 0 (
    echo [ОШИБКА] Не удалось создать правило для порта 47831.
    pause
    exit /b 1
)

netsh advfirewall firewall add rule name="ChampTKD Phone Remotes (47832)" dir=in action=allow protocol=TCP localport=47832 profile=private,domain remoteip=localsubnet >nul
if %errorlevel% neq 0 (
    echo [ОШИБКА] Не удалось создать правило для порта 47832.
    pause
    exit /b 1
)

echo [ГОТОВО] Порты 47831 и 47832 успешно открыты в Брандмауэре Windows!
echo Теперь другие ноутбуки и телефоны судей смогут подключаться по Wi-Fi.
echo.
pause
