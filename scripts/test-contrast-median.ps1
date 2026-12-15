# Deterministic checks for Get-MedianColor in contrast-evidence-first-slice.ps1.
# The helpers are read from the real script (not copied), so this test follows
# their source. It needs no launcher, UIA provider or desktop session: the color
# samples are synthetic objects shaped like Get-PixelAt output. Runs under both
# Windows PowerShell 5.1 and PowerShell 7. Not part of the required CI gate.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$source = Join-Path $PSScriptRoot 'contrast-evidence-first-slice.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "contrast-evidence-first-slice.ps1 does not parse: $($errors -join '; ')" }
foreach ($name in @('Get-Median', 'Get-MedianColor')) {
    $definition = $ast.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
    }, $true)
    if (!$definition) { throw "$name is missing from contrast-evidence-first-slice.ps1." }
    . ([scriptblock]::Create($definition.Extent.Text))
}

function New-Color([int]$R, [int]$G, [int]$B) {
    return [pscustomobject]@{ r = $R; g = $G; b = $B }
}
function New-ColorList([object[]]$Items) {
    $list = New-Object System.Collections.Generic.List[object]
    foreach ($item in $Items) { $list.Add($item) }
    return ,$list
}
function Assert-Color($Color, [int]$R, [int]$G, [int]$B, [string]$Case) {
    if ($null -eq $Color) { throw "$Case returned null instead of a color." }
    if ($Color.r -ne $R -or $Color.g -ne $G -or $Color.b -ne $B) {
        throw "$Case returned $($Color.r),$($Color.g),$($Color.b) instead of $R,$G,$B."
    }
}

# Empty: no samples still means "no color", not an exception.
if ($null -ne (Get-MedianColor (New-ColorList @()))) { throw 'The empty sample list did not return null.' }

# Single: the median of one sample is that sample.
Assert-Color (Get-MedianColor (New-ColorList @((New-Color 10 20 30)))) 10 20 30 'The single sample list'

# Multiple: per-channel median over a generic List[object] (the PR #369 crash).
$multiple = New-ColorList @((New-Color 10 100 1), (New-Color 20 200 2), (New-Color 30 300 3))
Assert-Color (Get-MedianColor $multiple) 20 200 2 'The multiple sample list'

# Even count: the median is the mean of the two middle values, rounded per channel.
$even = New-ColorList @((New-Color 0 10 20), (New-Color 10 30 40))
Assert-Color (Get-MedianColor $even) 5 20 30 'The even sample list'

# Array input keeps the same semantics as the list input.
Assert-Color (Get-MedianColor @((New-Color 10 100 1), (New-Color 20 200 2), (New-Color 30 300 3))) 20 200 2 'The array input'

# The piped cluster colors used by Get-TextCluster are an array of colors.
$cluster = @([pscustomobject]@{ color = (New-Color 10 100 1) }, [pscustomobject]@{ color = (New-Color 30 300 3) })
Assert-Color (Get-MedianColor @($cluster | ForEach-Object { $_.color })) 20 200 2 'The piped cluster colors'

# A single color object (not a list) is one sample.
Assert-Color (Get-MedianColor (New-Color 7 8 9)) 7 8 9 'The single color object'

'PASS Get-MedianColor keeps empty, single, multiple and array sample semantics from a generic List[object].'
