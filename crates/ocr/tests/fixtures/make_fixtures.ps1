# OCR 테스트 픽스처를 다시 만듭니다. Windows PowerShell 5.1에서 실행합니다(System.Drawing 필요).
#   powershell -NoProfile -ExecutionPolicy Bypass -File crates\ocr\tests\fixtures\make_fixtures.ps1
# 한글이 깨지지 않도록 이 파일은 BOM 있는 UTF-8로 저장합니다.
Add-Type -AssemblyName System.Drawing

function New-Fixture([string]$Out, [string]$Font, [string]$Line1, [string]$Line2) {
    $bmp = New-Object System.Drawing.Bitmap 560, 140
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.Clear([System.Drawing.Color]::White)
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $f = New-Object System.Drawing.Font($Font, 26, [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)
    $g.DrawString($Line1, $f, [System.Drawing.Brushes]::Black, 20, 24)
    $g.DrawString($Line2, $f, [System.Drawing.Brushes]::Black, 20, 80)
    $g.Dispose()
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

$dir = $PSScriptRoot
New-Fixture "$dir\ko_en.png" 'Malgun Gothic' '결제 완료 Payment 12345' '영수증을 확인하세요 Receipt'
New-Fixture "$dir\ja.png" 'Yu Gothic UI' 'ファイルを保存しました' '設定を開く 2024年12月'
