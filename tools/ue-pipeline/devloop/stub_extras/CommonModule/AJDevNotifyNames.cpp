// ajdev: readable notify-track labels for the game's common notifies (stub_extras, editor display only).
#include "CommonModule.h"
#include "NiagaraSystem.h"
#include "Particles/ParticleSystem.h"

static FString AJDevFx(const FName& Name, const UObject* T)
{
	return TEXT("FX ") + (!Name.IsNone() ? Name.ToString() : T ? T->GetName() : FString(TEXT("(none)")));
}

FString UAN_PlayEffectBase::GetNotifyName_Implementation() const { return AJDevFx(EffectName, PSTemplate); }
FString UANS_PlayEffectBase::GetNotifyName_Implementation() const { return AJDevFx(EffectName, PSTemplate); }
FString UAN_PlayEffectBase_Niagara::GetNotifyName_Implementation() const { return AJDevFx(EffectName, NiagaraTemplate); }
FString UANS_PlayEffectBase_Niagara::GetNotifyName_Implementation() const { return AJDevFx(EffectName, NiagaraTemplate); }
FString UAN_PlaySound::GetNotifyName_Implementation() const
{
	return FString(TEXT("Sound ")) + (SoundName.IsEmpty() ? FString(TEXT("(none)")) : SoundName);
}
