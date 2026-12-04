using UnrealBuildTool;
public class UrFxAJLayout : ModuleRules
{
	public UrFxAJLayout(ReadOnlyTargetRules Target) : base(Target)
	{
		PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
		PrivateDependencyModuleNames.AddRange(new string[] { "Core", "RenderCore", "RHI" });
	}
}
