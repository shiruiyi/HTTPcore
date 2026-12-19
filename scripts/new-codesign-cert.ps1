# Create a self-signed code-signing certificate for local builds.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\new-codesign-cert.ps1
# The private key stays in Cert:\CurrentUser\My. Only the public .cer is exported.
param(
    [string]$Subject = 'CN=shiruiyi',
    [string]$FriendlyName = 'HTTPcore Code Signing (self-signed)',
    [int]$Years = 3,
    [string]$PublicCertPath = ''
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $PublicCertPath) {
    $PublicCertPath = Join-Path $root 'installer\codesign\HTTPcore-codesign.cer'
}
$notAfter = (Get-Date).AddYears($Years)
$cert = New-SelfSignedCertificate `
    -Type CodeSigningCert `
    -Subject $Subject `
    -FriendlyName $FriendlyName `
    -KeyAlgorithm RSA `
    -KeyLength 3072 `
    -HashAlgorithm SHA256 `
    -KeyUsage DigitalSignature `
    -KeyExportPolicy Exportable `
    -CertStoreLocation 'Cert:\CurrentUser\My' `
    -NotAfter $notAfter

$dir = Split-Path -Parent $PublicCertPath
if (-not (Test-Path -LiteralPath $dir)) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
}
Export-Certificate -Cert $cert -FilePath $PublicCertPath -Type CERT | Out-Null

Write-Output "Subject: $($cert.Subject)"
Write-Output "Thumbprint: $($cert.Thumbprint)"
Write-Output "Valid: $($cert.NotBefore) -> $($cert.NotAfter)"
Write-Output "Public certificate: $PublicCertPath"
Write-Output 'Private key remains in Cert:\CurrentUser\My and is not exported.'
