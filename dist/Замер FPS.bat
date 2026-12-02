@echo off
rem FPS check: plays as usual and writes perf.txt next to the game every 5 s.
cd /d "%~dp0"
start "" "MedievalRPG.exe" --perf
