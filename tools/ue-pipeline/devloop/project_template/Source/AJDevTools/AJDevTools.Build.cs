using UnrealBuildTool;

// Editor-only helpers for the ajdev loop (montage rebuild from CUE4Parse JSON). Needs no game module.
public class AJDevTools : ModuleRules
{
	public AJDevTools(ReadOnlyTargetRules Target) : base(Target)
	{
		PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
		PublicDependencyModuleNames.AddRange(new string[] { "Core", "CoreUObject", "Engine", "Json", "UnrealEd", "AssetRegistry" });
	}
}
