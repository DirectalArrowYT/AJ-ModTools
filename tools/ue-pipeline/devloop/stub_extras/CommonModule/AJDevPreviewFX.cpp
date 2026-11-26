// ajdev editor preview for the game's effect notifies (stub_extras, added by gen_stubs.py).
// Spawns PSTemplate / NiagaraTemplate only in editor preview worlds (montage / animation editor), so you can see an
// effect you add to a move. None of this is cooked into a pak: in game, the game's own notify code runs.
#include "CommonModule.h"
#include "Components/SkeletalMeshComponent.h"
#include "Kismet/GameplayStatics.h"
#include "Particles/ParticleSystemComponent.h"
#include "NiagaraComponent.h"
#include "NiagaraFunctionLibrary.h"

namespace AJDevPreview
{
static bool InPreview(USkeletalMeshComponent* Mesh)
{
	UWorld* W = Mesh ? Mesh->GetWorld() : nullptr;
	return W && W->WorldType == EWorldType::EditorPreview;
}

static FVector Scale(const FVector& S)
{
	return S.IsNearlyZero() ? FVector(1.f) : S;   // stub default is 0; the game's is presumably 1
}

static FTransform At(USkeletalMeshComponent* Mesh, FName Socket, const FVector& Loc, const FRotator& Rot, const FVector& S)
{
	const FTransform M = Mesh->GetSocketTransform(Socket);
	return FTransform(M.GetRotation() * FQuat(Rot), M.TransformPosition(Loc), Scale(S));
}

static void Cascade(USkeletalMeshComponent* Mesh, UParticleSystem* T, bool bAttached, FName Socket, const FVector& Loc,
                    const FRotator& Rot, const FVector& S)
{
	if (!T || !InPreview(Mesh))
		return;
	UE_LOG(LogTemp, Log, TEXT("AJDev preview: %s at %s"), *T->GetName(), *Socket.ToString());
	if (bAttached)
		UGameplayStatics::SpawnEmitterAttached(T, Mesh, Socket, Loc, Rot, Scale(S));
	else
		UGameplayStatics::SpawnEmitterAtLocation(Mesh->GetWorld(), T, At(Mesh, Socket, Loc, Rot, S));
}

static void Niagara(USkeletalMeshComponent* Mesh, UNiagaraSystem* T, bool bAttached, FName Socket, const FVector& Loc,
                    const FRotator& Rot, const FVector& S)
{
	if (!T || !InPreview(Mesh))
		return;
	UE_LOG(LogTemp, Log, TEXT("AJDev preview: %s at %s"), *T->GetName(), *Socket.ToString());
	if (bAttached)
		UNiagaraFunctionLibrary::SpawnSystemAttached(T, Mesh, Socket, Loc, Rot, Scale(S), EAttachLocation::KeepRelativeOffset,
		                                             true, ENCPoolMethod::None);
	else
	{
		const FTransform X = At(Mesh, Socket, Loc, Rot, S);
		UNiagaraFunctionLibrary::SpawnSystemAtLocation(Mesh, T, X.GetLocation(), X.Rotator(), X.GetScale3D());
	}
}

static void Stop(USkeletalMeshComponent* Mesh, UObject* T)
{
	if (!T || !InPreview(Mesh))
		return;
	for (USceneComponent* C : Mesh->GetAttachChildren())
	{
		if (UParticleSystemComponent* P = Cast<UParticleSystemComponent>(C); P && P->Template == T)
			P->DeactivateSystem();
		else if (UNiagaraComponent* N = Cast<UNiagaraComponent>(C); N && N->GetAsset() == T)
			N->Deactivate();
	}
}
}

void UAN_PlayEffectBase::Notify(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, const FAnimNotifyEventReference& EventReference)
{
	Super::Notify(MeshComp, Animation, EventReference);
	AJDevPreview::Cascade(MeshComp, PSTemplate, Attached, SocketName, LocationOffset, RotationOffset, RelativeScale3D);
}

void UAN_PlayEffectBase_Niagara::Notify(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, const FAnimNotifyEventReference& EventReference)
{
	Super::Notify(MeshComp, Animation, EventReference);
	AJDevPreview::Niagara(MeshComp, NiagaraTemplate, Attached, SocketName, LocationOffset, RotationOffset, RelativeScale3D);
}

void UANS_PlayEffectBase::NotifyBegin(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, float TotalDuration, const FAnimNotifyEventReference& EventReference)
{
	Super::NotifyBegin(MeshComp, Animation, TotalDuration, EventReference);
	AJDevPreview::Cascade(MeshComp, PSTemplate, Attached, SocketName, LocationOffset, RotationOffset, RelativeScale3D);
}

void UANS_PlayEffectBase::NotifyEnd(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, const FAnimNotifyEventReference& EventReference)
{
	Super::NotifyEnd(MeshComp, Animation, EventReference);
	AJDevPreview::Stop(MeshComp, PSTemplate);
}

void UANS_PlayEffectBase_Niagara::NotifyBegin(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, float TotalDuration, const FAnimNotifyEventReference& EventReference)
{
	Super::NotifyBegin(MeshComp, Animation, TotalDuration, EventReference);
	AJDevPreview::Niagara(MeshComp, NiagaraTemplate, Attached, SocketName, LocationOffset, RotationOffset, RelativeScale3D);
}

void UANS_PlayEffectBase_Niagara::NotifyEnd(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, const FAnimNotifyEventReference& EventReference)
{
	Super::NotifyEnd(MeshComp, Animation, EventReference);
	AJDevPreview::Stop(MeshComp, NiagaraTemplate);
}
