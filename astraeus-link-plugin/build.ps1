# Builds AstraeusLink.rbxmx: a plugin Script (src\Plugin.luau) with its ModuleScripts as children.
#   -Install  also copies it to %LOCALAPPDATA%\Roblox\Plugins
#   -Spec     also builds AstraeusLinkSpec.rbxmx (spec\Spec.luau with the modules as children; writes nothing when run)
param([switch]$Install, [switch]$Spec)
$ErrorActionPreference = 'Stop'
$modules = @('LinkPackage', 'Voxels', 'Importer')

function Build-Model($rootClass, $rootName, $rootFile, $out) {
    $document = [xml]'<roblox version="4"></roblox>'
    function Add-Script($parent, $class, $name, $file, $ref) {
        $item = $document.CreateElement('Item')
        $item.SetAttribute('class', $class)
        $item.SetAttribute('referent', $ref)
        $properties = $document.CreateElement('Properties')
        foreach ($pair in @(@('Name', $name), @('Source', [IO.File]::ReadAllText((Join-Path $PSScriptRoot "$file.luau"))))) {
            $property = $document.CreateElement('string')
            $property.SetAttribute('name', $pair[0])
            $property.InnerText = $pair[1]
            [void]$properties.AppendChild($property)
        }
        [void]$item.AppendChild($properties)
        [void]$parent.AppendChild($item)
        $item
    }
    $root = Add-Script $document.DocumentElement $rootClass $rootName $rootFile "Root$rootName"
    foreach ($m in $modules) { [void](Add-Script $root 'ModuleScript' $m "src\$m" "$rootName$m") }
    $destination = Join-Path $PSScriptRoot $out
    $document.Save($destination)
    Write-Output "Built $destination"
    $destination
}

$plugin = Build-Model 'Script' 'Astraeus Link' 'src\Plugin' 'AstraeusLink.rbxmx' | Select-Object -Last 1
if ($Spec) { [void](Build-Model 'ModuleScript' 'AstraeusLinkSpec' 'spec\Spec' 'AstraeusLinkSpec.rbxmx') }
if ($Install) {
    $dir = Join-Path $env:LOCALAPPDATA 'Roblox\Plugins'
    Copy-Item $plugin (Join-Path $dir 'AstraeusLink.rbxmx')
    Write-Output "Installed to $dir"
}
