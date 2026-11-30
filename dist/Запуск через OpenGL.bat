@echo off
rem Old video card without Vulkan/DirectX 12: draw through OpenGL, low graphics.
cd /d "%~dp0"
start "" "MedievalRPG.exe" --gpu=gl --safe
