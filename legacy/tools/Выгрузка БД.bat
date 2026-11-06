@echo off
cd /d "%~dp0"
mkdir dump 2>nul
set M="%~dp0База\MySQL\bin\mysql.exe" -uroot -h127.0.0.1 twd
echo Checking MySQL...
%M% -e "select 1" >nul 2>&1
if errorlevel 1 (
  echo MySQL is not running - starting it...
  start "MySQL TWD - DO NOT CLOSE" "%~dp0База\MySQL\bin\mysqld-nt.exe" --console --basedir="%~dp0База\MySQL" --datadir="%~dp0База\MySQL\data"
  timeout /t 6 >nul
)
for %%T in (twdcontest twdmatch twdages twdregions results systypes systree sysattr twdheader casting) do (
  echo Dumping %%T ...
  %M% -e "select * from %%T" > "dump\%%T.txt" 2> "dump\%%T.err"
)
echo Done. Files are in %~dp0dump
pause
