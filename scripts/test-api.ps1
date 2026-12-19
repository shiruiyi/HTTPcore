# HTTPcore 服务端接口回归测试（需服务端已运行）。全部使用 curl 发送，避开 PowerShell 5.1 的编码坑。
param([string]$Dir = 'E:\HTTPcore\target\x86_64-pc-windows-gnu\debug')
$ErrorActionPreference = 'Continue'
$base = 'https://127.0.0.1:48620'
$debugDir = $Dir
$share = "$debugDir\share"
$cfg = Get-Content "$debugDir\data\config.json" -Raw | ConvertFrom-Json
$enc8 = New-Object System.Text.UTF8Encoding $false
$pass = 0; $fail = 0
$tok = ''

function Check($name, $cond, $detail = '') {
    if ($cond) { $script:pass++; Write-Output "  PASS  $name $detail" }
    else { $script:fail++; Write-Output "  FAIL  $name $detail" }
}
function UrlEnc($s) { [uri]::EscapeDataString($s) }

function Call($method, $pathAndQuery, $body = $null) {
    $bf = "$env:TEMP\hc_body.json"
    $of = "$env:TEMP\hc_out.json"
    Remove-Item $of -ErrorAction SilentlyContinue
    $a = @('-sk', '-o', $of, '-w', '%{http_code}', '-X', $method, "$base$pathAndQuery")
    if ($tok) { $a += @('-H', "Authorization: Bearer $tok") }
    if ($null -ne $body) {
        [IO.File]::WriteAllText($bf, ($body | ConvertTo-Json -Depth 6), $enc8)
        $a += @('-H', 'Content-Type: application/json', '--data-binary', "@$bf")
    }
    $code = & curl.exe @a
    $txt = ''
    if (Test-Path $of) { $txt = Get-Content $of -Raw -Encoding UTF8 }
    $json = $null
    if ($txt) { try { $json = $txt | ConvertFrom-Json } catch { } }
    [pscustomobject]@{ Code = [int]$code; Text = $txt; Json = $json }
}

Write-Output "== 清理旧测试数据 =="
Remove-Item "$share\笔记" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "$share\上传" -Recurse -Force -ErrorAction SilentlyContinue

Write-Output "== 配对 =="
$r = Call 'POST' '/api/pair' @{ code = $cfg.pair_code; name = '测试手机'; mac_hash = 'deadbeef' }
Check '配对 200' ($r.Code -eq 200) "code=$($r.Code)"
if ($r.Json) { $tok = $r.Json.token }
Check '返回 token' ($tok.Length -gt 32)
Check '返回 server_id' ($r.Json.server_id -eq $cfg.server_id)

$bad = Call 'POST' '/api/pair' @{ code = '000000x'; name = 'x' }
Check '错误配对码 401' ($bad.Code -eq 401)

$save = $tok; $tok = ''
$r = Call 'GET' '/api/fs/list?path='
Check '无令牌 401' ($r.Code -eq 401)
$tok = $save

Write-Output "== 路径安全 =="
$r = Call 'GET' '/api/fs/list?path=..%2F..%2FWindows'
Check '拒绝 ..' ($r.Code -eq 403)
$r = Call 'GET' "/api/fs/stat?path=$([uri]::EscapeDataString('C:/Windows/win.ini'))"
Check '拒绝盘符' ($r.Code -eq 403)

Write-Output "== 目录与文本 =="
$r = Call 'POST' '/api/fs/mkdir' @{ path = '笔记/子目录' }
Check '建目录 200' ($r.Code -eq 200)
$txt = "# 你好`n这是手机写入的中文文本。`n第三行 emoji 🚀"
$r = Call 'PUT' '/api/fs/text' @{ path = '笔记/测试.md'; content = $txt; etag = $null }
Check '写文本 200' ($r.Code -eq 200)
Check '返回 etag' ($r.Json.etag.Length -gt 0)
$r = Call 'GET' "/api/fs/text?path=$(UrlEnc '笔记/测试.md')"
Check '读回内容一致' ($r.Json.content -ceq $txt)
$r = Call 'PUT' '/api/fs/text' @{ path = '笔记/测试.md'; content = 'x'; etag = 'stale' }
Check '过期 etag 409' ($r.Code -eq 409)
$r = Call 'GET' "/api/fs/list?path=$(UrlEnc '笔记')"
$hit = @($r.Json.entries) | Where-Object { $_.path -eq '笔记/测试.md' }
Check '列目录含测试.md' (@($hit).Count -eq 1)
Check '中文文件名正确' (@($hit)[0].name -eq '测试.md')
Check 'kind 识别为 text' (@($hit)[0].kind -eq 'text')

Write-Output "== 上传 / Range =="
$tmp = Join-Path $env:TEMP 'hc_test.bin'
$bytes = New-Object byte[] (5 * 1024 * 1024); (New-Object Random 42).NextBytes($bytes); [IO.File]::WriteAllBytes($tmp, $bytes)
$r = Call 'POST' "/api/fs/upload?path=$(UrlEnc '上传/大文件.bin')&offset=0&total=$($bytes.Length)" $null
Write-Output ""
$of = "$env:TEMP\hc_up.json"
$code = curl.exe -sk -o $of -w '%{http_code}' -X POST "$base/api/fs/upload?path=$([uri]::EscapeDataString('上传/大文件.bin'))&offset=0&total=$($bytes.Length)" -H "Authorization: Bearer $tok" -H 'Content-Type: application/octet-stream' --data-binary "@$tmp"
$up = Get-Content $of -Raw -Encoding UTF8 | ConvertFrom-Json
Check '上传 200' ($code -eq '200') "code=$code"
Check '上传 done' ($up.done -eq $true) "offset=$($up.offset)"
$r = Call 'GET' "/api/fs/stat?path=$(UrlEnc '上传/大文件.bin')"
Check '服务端大小一致' ($r.Json.size -eq $bytes.Length) "size=$($r.Json.size)"
Check 'kind 识别为 other' ($r.Json.kind -eq 'other')

$out = Join-Path $env:TEMP 'hc_range.bin'
curl.exe -sk -H "Authorization: Bearer $tok" -r 100-199 -o $out "$base/api/fs/raw?path=$([uri]::EscapeDataString('上传/大文件.bin'))"
$rb = [IO.File]::ReadAllBytes($out)
Check 'Range 长度 100' ($rb.Length -eq 100)
Check 'Range 内容正确' ([System.Linq.Enumerable]::SequenceEqual([byte[]]$rb, [byte[]]$bytes[100..199]))

Write-Output "== 消息 =="
$r = Call 'POST' '/api/msg/send' @{ kind = 'text'; text = 'https://example.com/分享?q=1' }
Check '发消息 200' ($r.Code -eq 200)
$mid = $r.Json.id
$r = Call 'GET' '/api/msg/list?limit=100'
$found = @($r.Json.messages) | Where-Object { $_.id -eq $mid }
Check '消息已持久化' (@($found).Count -eq 1) "id=$mid"
Check '消息文本正确' (@($found)[0].text -eq 'https://example.com/分享?q=1')
$fm = @($r.Json.messages) | Where-Object { $_.kind -eq 'file' -and $_.file.name -eq '大文件.bin' }
Check '上传自动生成文件消息' (@($fm).Count -ge 1)

Write-Output "== 重命名 / 删除 =="
$r = Call 'POST' '/api/fs/rename' @{ from = '笔记/测试.md'; to = '笔记/改名.md' }
Check '重命名 200' ($r.Code -eq 200)
$r = Call 'GET' "/api/fs/stat?path=$(UrlEnc '笔记/改名.md')"
Check '重命名生效' ($r.Json.name -eq '改名.md')
$r = Call 'POST' '/api/fs/delete' @{ paths = @('笔记/改名.md') }
Check '删除 200' ($r.Code -eq 200)
$r = Call 'GET' "/api/fs/stat?path=$(UrlEnc '笔记/改名.md')"
Check '删除后 404' ($r.Code -eq 404)

Write-Output "== 断点续传 =="
$big = Join-Path $env:TEMP 'hc_big.bin'
$sz = 6 * 1024 * 1024
$bigBytes = New-Object byte[] $sz
(New-Object Random 7).NextBytes($bigBytes)
[IO.File]::WriteAllBytes($big, $bigBytes)
$cut = 3 * 1024 * 1024
$h1 = Join-Path $env:TEMP 'hc_h1.bin'
$h2 = Join-Path $env:TEMP 'hc_h2.bin'
[IO.File]::WriteAllBytes($h1, $bigBytes[0..($cut - 1)])
[IO.File]::WriteAllBytes($h2, $bigBytes[$cut..($sz - 1)])
$of2 = Join-Path $env:TEMP 'hc_up2.json'
$rel = '上传/续传.bin'
curl.exe -sk -o $of2 -w '%{http_code}' -X POST "$base/api/fs/upload?path=$([uri]::EscapeDataString($rel))&offset=0&total=$sz" -H "Authorization: Bearer $tok" -H 'Content-Type: application/octet-stream' --data-binary "@$h1" | Out-Null
$st1 = (curl.exe -sk "$base/api/fs/upload/status?path=$([uri]::EscapeDataString($rel))" -H "Authorization: Bearer $tok" | ConvertFrom-Json)
Check '中断后能查到已上传偏移' ($st1.uploaded -eq $cut) "uploaded=$($st1.uploaded)"
curl.exe -sk -o $of2 -w '%{http_code}' -X POST "$base/api/fs/upload?path=$([uri]::EscapeDataString($rel))&offset=$($st1.uploaded)&total=$sz" -H "Authorization: Bearer $tok" -H 'Content-Type: application/octet-stream' --data-binary "@$h2" | Out-Null
$fin = (curl.exe -sk "$base/api/fs/stat?path=$([uri]::EscapeDataString($rel))" -H "Authorization: Bearer $tok" | ConvertFrom-Json)
Check '续传后大小正确' ($fin.size -eq $sz) "size=$($fin.size)"
$dl = Join-Path $env:TEMP 'hc_resume_dl.bin'
curl.exe -sk -H "Authorization: Bearer $tok" -o $dl "$base/api/fs/raw?path=$([uri]::EscapeDataString($rel))"
Check '续传后内容一致' ((Get-FileHash $dl -Algorithm SHA256).Hash -eq (Get-FileHash $big -Algorithm SHA256).Hash)

Write-Output "== 分类 / 打包 / 清空 =="
$cat = (curl.exe -sk "$base/api/fs/category?kind=text" -H "Authorization: Bearer $tok" | ConvertFrom-Json)
Check '分类接口可用' ($null -ne $cat.total) "total=$($cat.total)"
$zw = Join-Path $env:TEMP 'hc_zip.zip'
$zc = curl.exe -sk -o $zw -w '%{http_code}' "$base/api/fs/zip?path=$([uri]::EscapeDataString('上传'))" -H "Authorization: Bearer $tok"
Check '文件夹打包 200' ($zc -eq '200')
Check 'zip 非空' ((Get-Item $zw).Length -gt 1000)
$cl = (curl.exe -sk -X POST "$base/api/msg/clear" -H "Authorization: Bearer $tok" | ConvertFrom-Json)
$after = (curl.exe -sk "$base/api/msg/list?limit=5" -H "Authorization: Bearer $tok" | ConvertFrom-Json)
Check '消息已清空' ((@($after.messages)).Count -eq 0) "cleared=$($cl.cleared)"

Write-Output ""
Write-Output "结果: PASS=$pass FAIL=$fail"
if ($fail -gt 0) { exit 1 }
