param(
  [Parameter(Mandatory=$true)][ValidateSet('create','check','extract')][string]$Mode,
  [Parameter(Mandatory=$true)][string]$Source,
  [Parameter(Mandatory=$true)][string]$Destination
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$resolvedSource = [System.IO.Path]::GetFullPath($Source)
if ($Mode -eq 'create') {
  $parent = Split-Path -Parent $Destination
  if ($parent) { New-Item -ItemType Directory -Path $parent -Force | Out-Null }
  Compress-Archive -LiteralPath $resolvedSource -DestinationPath $Destination -Force
  exit 0
}
$resolvedDestination = [System.IO.Path]::GetFullPath($Destination)
$archive = [System.IO.Compression.ZipFile]::OpenRead($resolvedDestination)
try {
  $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace('\', '/').TrimEnd('/') })
  if ($Mode -eq 'check') {
    $entries | ConvertTo-Json -Compress
  } else {
    [System.IO.Directory]::CreateDirectory($resolvedSource) | Out-Null
    $rootPrefix = $resolvedSource.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
    foreach ($entry in $archive.Entries) {
      $target = [System.IO.Path]::GetFullPath((Join-Path $resolvedSource $entry.FullName))
      if (-not $target.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        if ($target -ne $resolvedSource.TrimEnd([System.IO.Path]::DirectorySeparatorChar)) {
          throw "Archive entry escapes destination: $($entry.FullName)"
        }
        continue
      }
      if ($entry.Name -eq '') {
        [System.IO.Directory]::CreateDirectory($target) | Out-Null
        continue
      }
      [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($target)) | Out-Null
      $inputStream = $entry.Open()
      try {
        $outputStream = [System.IO.File]::Create($target)
        try { $inputStream.CopyTo($outputStream) } finally { $outputStream.Dispose() }
      } finally {
        $inputStream.Dispose()
      }
    }
  }
} finally {
  $archive.Dispose()
}
