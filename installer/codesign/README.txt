HTTPcore code-signing public certificate (self-signed)

File: HTTPcore-codesign.cer
Subject: CN=shiruiyi
Thumbprint: A366E6D39EC4474BF3F029D0E27479CDA3D927EB
Validity: 2026-12-19 to 2029-12-19

The Windows executables (HTTPcore.exe, HTTPcore-updater.exe and
HTTPcore-Setup.exe) are signed with the matching private key. The private key
is kept in the build machine's Cert:\CurrentUser\My store and is NOT included
in this source package or in any Release asset. Never distribute a .pfx/.p12
or the private key.

Windows does not trust this self-signed certificate by default. To let Windows
show the signature as trusted, import this public certificate into the current
user's Trusted Root Certification Authorities and Trusted Publishers stores:

  Import-Certificate -FilePath .\HTTPcore-codesign.cer -CertStoreLocation Cert:\CurrentUser\Root
  Import-Certificate -FilePath .\HTTPcore-codesign.cer -CertStoreLocation Cert:\CurrentUser\TrustedPublisher

Only import it if you trust the publisher behind this key. Otherwise the
signature is still present and can be inspected from the file's Digital
Signatures tab, but Windows may keep showing an "Unknown publisher" warning.

For public distribution, replace this self-signed certificate with a code
signing certificate issued by a trusted CA, or with your own certificate and
clear trust instructions.
