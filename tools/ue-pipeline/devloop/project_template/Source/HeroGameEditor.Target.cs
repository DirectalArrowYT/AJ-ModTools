using UnrealBuildTool;

public class HeroGameEditorTarget : TargetRules
{
	public HeroGameEditorTarget(TargetInfo Target) : base(Target)
	{
		Type = TargetType.Editor;
		DefaultBuildSettings = BuildSettingsVersion.V5;
		IncludeOrderVersion = EngineIncludeOrderVersion.Unreal5_4;
		ExtraModuleNames.AddRange(new string[] { "SystemModule", "CommonModule", "UIModule", "OutgameModule", "BattleModule", "AJDevTools" });
	}
}
