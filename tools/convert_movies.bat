@echo off
rem One-time conversion of DS1's movies for openDS on Windows (the same as convert_movies.sh):
rem Motion-JPEG frames (1280x720 and 640x360) and stereo MP3 sound in movWW\opends\.
rem Needs ffmpeg.exe (with libmp3lame) on PATH, only for this. openDS decodes both itself.
rem Usage: tools\convert_movies.bat "C:\Games\Dark Souls - Prepare to Die Edition"
setlocal
set "GAME=%~1"
if "%GAME%"=="" (
  echo usage: convert_movies.bat "game folder"
  exit /b 1
)
set "OUT=%GAME%\movWW\opends"
if not exist "%OUT%" mkdir "%OUT%"
for %%f in ("%GAME%\movWW\*.wmv") do (
  echo == %%~nf
  ffmpeg -hide_banner -v error -y -i "%%f" -an -c:v mjpeg -q:v 4 -pix_fmt yuvj420p -f mjpeg "%OUT%\%%~nf.hd.mjpeg" || exit /b 1
  ffmpeg -hide_banner -v error -y -i "%%f" -an -vf scale=640:360 -c:v mjpeg -q:v 5 -pix_fmt yuvj420p -f mjpeg "%OUT%\%%~nf.sd.mjpeg" || exit /b 1
  ffmpeg -hide_banner -v error -y -i "%%f" -vn -ac 2 -ar 48000 -c:a libmp3lame -b:a 192k "%OUT%\%%~nf.mp3" || exit /b 1
)
dir "%OUT%"
