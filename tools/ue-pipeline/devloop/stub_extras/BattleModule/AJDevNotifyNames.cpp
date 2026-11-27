// ajdev: readable notify-track labels for the game's battle notifies (stub_extras, editor display only).
// A value of 0 can also mean "not set in the game data" (the stubs have no real defaults), so 0 is shown as such.
#include "BattleModule.h"

FString UANS_AttackMelee::GetNotifyName_Implementation() const
{
	return MeleeName.IsNone() ? FString(TEXT("Hit")) : TEXT("Hit ") + MeleeName.ToString();
}
FString UANS_ActionCameraStart::GetNotifyName_Implementation() const
{
	return FOV > 1.f ? FString::Printf(TEXT("Camera fov %.0f"), FOV) : FString(TEXT("Camera"));
}
FString UANS_AnimSpeed::GetNotifyName_Implementation() const
{
	return Speed != 0.f ? FString::Printf(TEXT("Speed x%.2f"), Speed) : FString(TEXT("Speed (game default)"));
}
FString UAN_SetAttackMoveSpeedH::GetNotifyName_Implementation() const
{
	return FString::Printf(TEXT("Move H %.0f > %.0f in %.2fs"), InitialSpeedH, LastSpeedH, Time);
}
FString UAN_SetAttackMoveSpeedV::GetNotifyName_Implementation() const
{
	return FString::Printf(TEXT("Move V %.0f in %.2fs"), InitialSpeedV, Time);
}
