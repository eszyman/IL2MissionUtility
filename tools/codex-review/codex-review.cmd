@echo off
rem Has Codex (ChatGPT plan) review this repo, read-only.
rem   codex-review.cmd          bugs in changes not committed yet
rem   codex-review.cmd SHA      bugs in one commit
rem   codex-review.cmd ui       the whole UI (or double-click codex-review-ui.cmd)
rem Result: target\codex-review\findings.md, or target\codex-review\ui\findings.md
rem The result before it is kept next to it as findings-previous.md.

setlocal
cd /d "%~dp0..\.."
set "OUT=target\codex-review"
set "RULES=tools\codex-review\rules.md"
set "IMAGES="
if /i "%~1"=="ui" set "OUT=target\codex-review\ui"
if /i "%~1"=="ui" set "RULES=tools\codex-review\rules-ui.md"
if not exist "%OUT%" mkdir "%OUT%"

set "CODEX="
for %%P in (codex.cmd) do if not defined CODEX set "CODEX=%%~$PATH:P"
for %%P in (codex.exe) do if not defined CODEX set "CODEX=%%~$PATH:P"
if not defined CODEX if exist "%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe" set "CODEX=%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe"
if not defined CODEX if exist "%APPDATA%\npm\codex.cmd" set "CODEX=%APPDATA%\npm\codex.cmd"
if not defined CODEX goto nocodex

git --version >nul 2>&1
if errorlevel 1 goto nogit

call "%CODEX%" login status >nul 2>&1
if not errorlevel 1 goto loggedin
echo Codex is not logged in. Finish the ChatGPT login in your browser.
call "%CODEX%" login
call "%CODEX%" login status >nul 2>&1
if errorlevel 1 goto nologin
:loggedin

if exist "%OUT%\findings.md" move /y "%OUT%\findings.md" "%OUT%\findings-previous.md" >nul
del /q "%OUT%\changes.diff" "%OUT%\newfiles.txt" "%OUT%\prompt.md" "%OUT%\codex.log" >nul 2>&1
type nul > "%OUT%\newfiles.txt"
if /i "%~1"=="ui" goto ui
if not "%~1"=="" goto commit

set "WHAT=the changes in this repo that are not committed yet"
git --no-pager diff --no-color --no-ext-diff HEAD -- . ":(exclude)Cargo.lock" ":(exclude)*.Group" > "%OUT%\changes.diff"
if errorlevel 1 goto giterror
git ls-files --others --exclude-standard > "%OUT%\newfiles.txt"
goto haschanges

:commit
set "WHAT=commit %~1"
git --no-pager show --no-color --no-ext-diff "%~1" -- . ":(exclude)Cargo.lock" ":(exclude)*.Group" > "%OUT%\changes.diff"
if errorlevel 1 goto giterror

:haschanges
set "SIZE=0"
for %%F in ("%OUT%\changes.diff" "%OUT%\newfiles.txt") do if %%~zF GTR 0 set "SIZE=1"
if "%SIZE%"=="0" goto nochanges

> "%OUT%\prompt.md" echo Review %WHAT%.
>> "%OUT%\prompt.md" echo The diff is in target/codex-review/changes.diff.
>> "%OUT%\prompt.md" echo New files that are not in the diff (none if the list is empty):
type "%OUT%\newfiles.txt" >> "%OUT%\prompt.md"
>> "%OUT%\prompt.md" echo.
type "%RULES%" >> "%OUT%\prompt.md"

:run
echo Codex is reviewing %WHAT%.
echo It is read-only. A big change can take a while; leave this window open.
call "%CODEX%" exec%IMAGES% -s read-only -c model_reasoning_effort=high -o "%OUT%\findings.md" - < "%OUT%\prompt.md" > "%OUT%\codex.log" 2>&1
set "RC=%ERRORLEVEL%"

if not "%RC%"=="0" goto failed
if not exist "%OUT%\findings.md" goto failed
rem rules.md tells Codex to answer with this when it cannot read the code.
findstr /c:"REVIEW BLOCKED" "%OUT%\findings.md" >nul 2>&1
if not errorlevel 1 goto blocked

echo.
type "%OUT%\findings.md"
echo.
echo.
echo Saved to %OUT%\findings.md. Ask Claude to check the findings.
rem The search text is built in two parts so this file can never match itself.
set "PART=blocked by"
findstr /i /c:"%PART% policy" "%OUT%\codex.log" >nul 2>&1
if not errorlevel 1 echo Note: Codex was refused some commands. See "Not checked" in the findings.
set "RC=0"
goto end

:ui
set "WHAT=the user interface"
> "%OUT%\prompt.md" echo Review the user interface of this app.
>> "%OUT%\prompt.md" echo.
if exist "%OUT%\screens\index.md" type "%OUT%\screens\index.md" >> "%OUT%\prompt.md"
if not exist "%OUT%\screens\*.png" echo Note: no screenshots in %OUT%\screens, so Codex only sees the code.
for %%F in (%OUT%\screens\*.png) do call :addimage "%%F"
>> "%OUT%\prompt.md" echo.
type "%RULES%" >> "%OUT%\prompt.md"
goto run

:addimage
rem The path is relative and has no spaces, so it needs no quotes.
set "IMAGES=%IMAGES% -i %~1"
goto :eof

:nocodex
echo The Codex command line tool is not installed. The desktop app does not count.
echo Run this in PowerShell, then start this script again:
echo     irm https://chatgpt.com/codex/install.ps1 ^| iex
set "RC=1"
goto end

:nogit
echo Git was not found on PATH.
set "RC=1"
goto end

:nologin
echo The Codex login did not finish. Run this script again to retry.
set "RC=1"
goto end

:giterror
echo Git could not read the changes. If you gave a commit, check the SHA.
set "RC=1"
goto end

:nochanges
echo Nothing to review. To review a commit: codex-review.cmd SHA
set "RC=1"
goto end

:blocked
type "%OUT%\findings.md"
echo.
echo Codex could not read the code, so there is no review.
echo This usually means its Windows sandbox is not set up. Open PowerShell as
echo administrator, run this once, then try again:
echo     ^& "%CODEX%" sandbox setup --elevated --current-user
echo Details: %OUT%\codex.log
set "RC=1"
goto end

:failed
echo Codex stopped with an error. Last part of %OUT%\codex.log:
echo.
powershell -NoProfile -Command "Get-Content '%OUT%\codex.log' -Tail 15"
set "RC=1"

:end
rem Keep the window open when started with a double-click.
echo %CMDCMDLINE% | find /i "/c" >nul && pause
exit /b %RC%
