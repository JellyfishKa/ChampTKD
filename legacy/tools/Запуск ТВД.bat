@echo off
setlocal
cd /d "%~dp0"
set LOG=%~dp0startup.log
echo ==== %DATE% %TIME% ==== > "%LOG%"
echo Folder: %CD% >> "%LOG%"
echo. >> "%LOG%"
echo --- port 3306 before start: >> "%LOG%"
netstat -ano | findstr ":3306" >> "%LOG%"
echo --- mysql processes before start: >> "%LOG%"
tasklist | findstr /I "mysql maria" >> "%LOG%"
echo. >> "%LOG%"
echo Starting mysqld-nt.exe ... >> "%LOG%"
echo Starting MySQL (window stays open, do not close it)...
start "MySQL TWD - DO NOT CLOSE" "%~dp0База\MySQL\bin\mysqld-nt.exe" --console --basedir="%~dp0База\MySQL" --datadir="%~dp0База\MySQL\data"
timeout /t 6 >nul
echo --- port 3306 after start: >> "%LOG%"
netstat -ano | findstr ":3306" >> "%LOG%"
echo --- mysql processes after start: >> "%LOG%"
tasklist | findstr /I "mysql" >> "%LOG%"
echo. >> "%LOG%"
echo Starting twd_main.exe role=main ... >> "%LOG%"
start "" "%~dp0Программа\twd_main.exe" role=main
timeout /t 4 >nul
echo --- twd processes: >> "%LOG%"
tasklist | findstr /I "twd" >> "%LOG%"
echo.
echo ================ startup.log ================
type "%LOG%"
echo =============================================
echo If a window "MySQL TWD" opened, read its text too.
pause
