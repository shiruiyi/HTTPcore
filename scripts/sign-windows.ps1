# Sign Windows PE files with an Authenticode code-signing certificate.
# Certificate selection order:
#   1. -PfxPath (+ token from env HTTPCORE_CODE_SIGN_PFX_PASSWORD)
#   2. -Thumbprint (or env HTTPCORE_CODE_SIGN_THUMBPRINT)
#   3. newest certificate in Cert:\CurrentUser\My with a Code Signing EKU and private key
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-windows.ps1 -Path dist\HTTPcore-1.50.0.exe
param(
    [Parameter(Mandatory = $true)]
    [string[]]$Path,
    [string]$Thumbprint = $env:HTTPCORE_CODE_SIGN_THUMBPRINT,
    [string]$PfxPath = $env:HTTPCORE_CODE_SIGN_PFX,
    [string]$PfxPassword = $env:HTTPCORE_CODE_SIGN_PFX_PASSWORD,
    [string]$TimestampServer = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'

function Test-CodeSigningCert($cert) {
    if (-not $cert -or -not $cert.HasPrivateKey) { return $false }
    foreach ($eku in $cert.EnhancedKeyUsageList) {
        # In Windows PowerShell 5.1, ObjectId is a string, not an OID object.
        if ($eku.ObjectId -eq '1.3.6.1.5.5.7.3.3') { return $true }
    }
    return $false
}

$cert = $null
if ($PfxPath) {
    if (-not $PfxPassword) { throw 'PfxPassword is required when PfxPath is used.' }
    if (-not (Test-Path -LiteralPath $PfxPath)) { throw "PFX not found: $PfxPath" }
    $secure = ConvertTo-SecureString -String $PfxPassword -AsPlainText -Force
    $imported = Import-PfxCertificate -FilePath $PfxPath -CertStoreLocation 'Cert:\CurrentUser\My' -Password $secure
    $cert = @($imported | Where-Object { Test-CodeSigningCert $_ })[0]
    if (-not $cert) { throw 'The PFX does not contain a usable code-signing certificate.' }
}
elseif ($Thumbprint) {
    $cert = Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint"
    if (-not (Test-CodeSigningCert $cert)) { throw "Certificate $Thumbprint is not a code-signing certificate with a private key." }
}
else {
    $candidates = @(Get-ChildItem Cert:\CurrentUser\My | Where-Object { Test-CodeSigningCert $_ })
    if ($candidates.Count -eq 0) {
        throw 'No code-signing certificate with private key found. Run scripts\new-codesign-cert.ps1 first.'
    }
    $cert = $candidates | Sort-Object NotAfter -Descending | Select-Object -First 1
}

Write-Output "Signing with: $($cert.Subject) [$($cert.Thumbprint)]"

$failed = $false
foreach ($file in $Path) {
    if (-not (Test-Path -LiteralPath $file)) { throw "File not found: $file" }
    $common = @{
        FilePath = $file
        Certificate = $cert
        HashAlgorithm = 'SHA256'
    }
    $sig = $null
    if ($TimestampServer) {
        try {
            $sig = Set-AuthenticodeSignature @common -TimestampServer $TimestampServer
        }
        catch {
            Write-Warning "Timestamp failed for $file; signing without a timestamp: $($_.Exception.Message)"
            $sig = Set-AuthenticodeSignature @common
        }
    }
    else {
        $sig = Set-AuthenticodeSignature @common
    }

    if (-not $sig.SignerCertificate -or $sig.SignerCertificate.Thumbprint -ne $cert.Thumbprint) {
        Write-Warning "Signature check failed for $file : $($sig.StatusMessage)"
        $failed = $true
        continue
    }
    if ($sig.Status -in @('HashMismatch', 'NotSigned', 'NotTrusted', 'BadDigest', 'Incompatible')) {
        Write-Warning "Signature status for $file is $($sig.Status): $($sig.StatusMessage)"
        $failed = $true
        continue
    }
    Write-Output "Signed: $file [$($sig.Status)]"
    if ($sig.Status -eq 'UnknownError') {
        Write-Output '  Note: signature chain is not trusted yet. Import the public .cer into Trusted Root and Trusted Publishers to make Windows show it as trusted.'
    }
}

if ($failed) { throw 'One or more files could not be signed correctly.' }
