// Gameplay overlay for animation previews (montage / sequence editors). Editor only, never cooked.
//
// Each editor frame, for every skeletal mesh in an editor preview world that is playing a single animation asset,
// it draws what the game would do at the current time:
//   - the body capsule (green) with an arrow for the character's facing;
//   - the hitbox spheres of each active ANS_AttackMelee (red; orange = guessed attack, magenta = socket missing);
//   - the camera of each active ANS_ActionCameraStart (blue frustum aimed at its target; approximate, since the
//     game aims at the midpoint of both fighters and picks one camera by distance/depth conditions);
//   - a short yellow tick at the sound's bone when an AN_PlaySound fires.
// Data comes from <Project>/Saved/AJDev/overlay_<PlNN>.json, written by `ajdev.py import` (see overlay.py).
// Console: ajdev.Overlay 0/1/2 (2 also logs), ajdev.Overlay.MeshYaw (mesh yaw inside the character, default -90),
// ajdev.PreviewAt <seconds> (pause the previews at a time).

#include "AJDevOverlay.h"
#include "Animation/AnimMontage.h"
#include "Animation/AnimNotifies/AnimNotify.h"
#include "Animation/AnimNotifies/AnimNotifyState.h"
#include "Animation/AnimSequenceBase.h"
#include "Animation/AnimSingleNodeInstance.h"
#include "Components/SkeletalMeshComponent.h"
#include "Containers/Ticker.h"
#include "Dom/JsonObject.h"
#include "DrawDebugHelpers.h"
#include "Engine/SkeletalMesh.h"
#include "Engine/World.h"
#include "HAL/FileManager.h"
#include "HAL/IConsoleManager.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "UObject/UObjectIterator.h"
#include "UObject/UnrealType.h"

static TAutoConsoleVariable<int32> CVarOverlay(TEXT("ajdev.Overlay"), 1,
	TEXT("AJDev gameplay overlay in animation previews: 0 off, 1 on, 2 on and log what is drawn"));
static TAutoConsoleVariable<float> CVarMeshYaw(TEXT("ajdev.Overlay.MeshYaw"), -90.f,
	TEXT("Yaw of the mesh inside the character (the game's character blueprint). Used for facing and cameras."));

namespace AJDevOverlay
{
struct FShape { FName Socket; float Radius = 0; FVector Offset = FVector::ZeroVector; };
struct FData
{
	float CapR = 0, CapHH = 0;
	TMap<FString, TArray<FShape>> Attacks;
	TMap<FString, TArray<FString>> Montages;
	FDateTime Stamp;
};
static TMap<FString, FData> GData;
static FTSTicker::FDelegateHandle GTick;
static double GLastLog = 0;

static FString FighterOf(const FString& Path)   // /Game/Character/Player/Pl01/... -> Pl01
{
	TArray<FString> P;
	Path.ParseIntoArray(P, TEXT("/"));
	for (int32 i = 0; i + 1 < P.Num(); ++i)
		if (P[i] == TEXT("Player") || P[i] == TEXT("NPC")) return P[i + 1];
	return FString();
}

static const FData* Data(const FString& Pl)
{
	if (Pl.IsEmpty()) return nullptr;
	const FString F = FPaths::ProjectSavedDir() / TEXT("AJDev") / (TEXT("overlay_") + Pl + TEXT(".json"));
	const FDateTime T = IFileManager::Get().GetTimeStamp(*F);
	if (T == FDateTime::MinValue()) return nullptr;
	FData* D = GData.Find(Pl);
	if (D && D->Stamp == T) return D;
	FString Txt;
	TSharedPtr<FJsonObject> J;
	if (!FFileHelper::LoadFileToString(Txt, *F) || !FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Txt), J) || !J)
		return nullptr;
	FData N;
	N.Stamp = T;
	if (const TSharedPtr<FJsonObject>* C; J->TryGetObjectField(TEXT("capsule"), C))
	{
		N.CapR = (*C)->GetNumberField(TEXT("radius"));
		N.CapHH = (*C)->GetNumberField(TEXT("half_height"));
	}
	if (const TSharedPtr<FJsonObject>* A; J->TryGetObjectField(TEXT("attacks"), A))
		for (const auto& KV : (*A)->Values)
		{
			TArray<FShape>& L = N.Attacks.Add(KV.Key);
			for (const TSharedPtr<FJsonValue>& V : KV.Value->AsArray())
			{
				const TSharedPtr<FJsonObject> O = V->AsObject();
				FShape S;
				S.Socket = FName(O->GetStringField(TEXT("socket")));
				S.Radius = O->GetNumberField(TEXT("radius"));
				const TArray<TSharedPtr<FJsonValue>>& Off = O->GetArrayField(TEXT("offset"));
				if (Off.Num() == 3) S.Offset = FVector(Off[0]->AsNumber(), Off[1]->AsNumber(), Off[2]->AsNumber());
				L.Add(S);
			}
		}
	if (const TSharedPtr<FJsonObject>* M; J->TryGetObjectField(TEXT("montages"), M))
		for (const auto& KV : (*M)->Values)
		{
			TArray<FString>& L = N.Montages.Add(KV.Key);
			for (const TSharedPtr<FJsonValue>& V : KV.Value->AsArray()) L.Add(V->AsString());
		}
	UE_LOG(LogTemp, Log, TEXT("AJDev overlay: loaded %s (%d attacks, %d montages)"), *F, N.Attacks.Num(), N.Montages.Num());
	return &GData.Add(Pl, MoveTemp(N));
}

template <typename T> static const T* Prop(const UObject* O, const TCHAR* Name)
{
	const FProperty* P = O ? O->GetClass()->FindPropertyByName(Name) : nullptr;
	return P && P->ElementSize == sizeof(T) ? P->ContainerPtrToValuePtr<T>(O) : nullptr;   // size check: stubs may differ
}

static FString PropText(const UObject* O, const TCHAR* Name)
{
	const FProperty* P = O ? O->GetClass()->FindPropertyByName(Name) : nullptr;
	FString S;
	if (P) P->ExportTextItem_Direct(S, P->ContainerPtrToValuePtr<void>(O), nullptr, nullptr, PPF_None);
	return S;
}

static bool IsA(const UObject* O, const TCHAR* ClassName)   // by name: AJDevTools does not link the game modules
{
	for (const UClass* C = O ? O->GetClass() : nullptr; C; C = C->GetSuperClass())
		if (C->GetName() == ClassName) return true;
	return false;
}

static void DrawOne(USkeletalMeshComponent* C, UAnimSequenceBase* A, float T, const FData* D, bool bLog, TArray<FString>& Said)
{
	UWorld* W = C->GetWorld();
	FTransform CT = C->GetComponentTransform();
	// Root motion: the preview doesn't move the component, the root bone carries the body away from it. The game's
	// capsule follows the root motion, so put ours under the root bone (ground height kept) and turn it with it.
	if (C->GetNumBones() > 0 && C->GetSkeletalMeshAsset())
	{
		const FTransform Root = C->GetBoneTransform(0, FTransform::Identity);   // component space
		const FTransform& Ref = C->GetSkeletalMeshAsset()->GetRefSkeleton().GetRefBonePose()[0];
		const FVector Move = Root.GetLocation() - Ref.GetLocation();
		const FQuat Turn = Root.GetRotation() * Ref.GetRotation().Inverse();
		CT = FTransform(CT.GetRotation() * Turn, CT.TransformPosition(FVector(Move.X, Move.Y, 0)), CT.GetScale3D());
	}
	const FQuat ActorQ = CT.GetRotation() * FRotator(0, CVarMeshYaw.GetValueOnGameThread(), 0).Quaternion().Inverse();
	const FVector Center = CT.GetLocation() + FVector(0, 0, D ? D->CapHH : 88.f);
	if (D && D->CapR > 0)
	{
		DrawDebugCapsule(W, Center, D->CapHH, D->CapR, FQuat::Identity, FColor(60, 200, 90));
		DrawDebugDirectionalArrow(W, Center, Center + ActorQ.GetForwardVector() * (D->CapR + 40), 20, FColor(60, 200, 90));
	}
	// ordinal of each ANS_AttackMelee in time order -> which of the montage's attack keys it uses
	TArray<const FAnimNotifyEvent*> Melee;
	for (const FAnimNotifyEvent& E : A->Notifies)
		if (E.NotifyStateClass && IsA(E.NotifyStateClass.Get(), TEXT("ANS_AttackMelee"))) Melee.Add(&E);
	Melee.Sort([](const FAnimNotifyEvent& X, const FAnimNotifyEvent& Y) { return X.GetTriggerTime() < Y.GetTriggerTime(); });
	const TArray<FString>* Keys = D ? D->Montages.Find(A->GetName()) : nullptr;

	for (const FAnimNotifyEvent& E : A->Notifies)
	{
		const float S = E.GetTriggerTime(), End = E.GetEndTriggerTime();
		if (E.NotifyStateClass)
		{
			if (T < S || T > End) continue;
			UObject* N = E.NotifyStateClass.Get();
			if (IsA(N, TEXT("ANS_AttackMelee")))
			{
				FString Key;
				if (const FName* MN = Prop<FName>(N, TEXT("MeleeName")); MN && !MN->IsNone()) Key = MN->ToString();
				const bool bGuess = Key.IsEmpty();
				if (bGuess && Keys && Keys->Num()) Key = (*Keys)[FMath::Min(Melee.IndexOfByKey(&E), Keys->Num() - 1)];
				const TArray<FShape>* Shapes = D && !Key.IsEmpty() ? D->Attacks.Find(Key) : nullptr;
				if (!Shapes)
				{
					DrawDebugSphere(W, Center + ActorQ.GetForwardVector() * 60, 12, 8, FColor(150, 150, 150));
					if (bLog) Said.Add(FString::Printf(TEXT("hit (no data: %s)"), Key.IsEmpty() ? TEXT("unknown attack") : *Key));
					continue;
				}
				for (const FShape& Sh : *Shapes)
				{
					const bool bSock = C->DoesSocketExist(Sh.Socket);
					const FTransform ST = bSock ? C->GetSocketTransform(Sh.Socket) : CT;
					const FVector P = ST.TransformPosition(Sh.Offset);
					const FColor Col = !bSock ? FColor::Magenta : bGuess ? FColor(255, 140, 0) : FColor::Red;
					DrawDebugSphere(W, P, Sh.Radius, 16, Col, false, -1.f, SDPG_Foreground);
					if (bLog) Said.Add(FString::Printf(TEXT("hit %s %s r=%.0f%s"), *Key, *Sh.Socket.ToString(), Sh.Radius, bSock ? TEXT("") : TEXT(" (no socket)")));
				}
			}
			else if (IsA(N, TEXT("ANS_ActionCameraStart")))
			{
				// Most of the game's action cameras have no Rotation: they sit at Location (around the character) and
				// aim at a target (CameraTargetType, e.g. Center) plus CameraTargetOffset, with AimRotation as roll.
				// The preview has no opponent, so the target is the character's capsule center.
				const FVector* L = Prop<FVector>(N, TEXT("Location"));
				const FRotator* R = Prop<FRotator>(N, TEXT("Rotation"));
				const FVector* TO = Prop<FVector>(N, TEXT("CameraTargetOffset"));
				const float* Roll = Prop<float>(N, TEXT("AimRotation"));
				const float* Fov = Prop<float>(N, TEXT("FOV"));
				const int32* Id = Prop<int32>(N, TEXT("CameraId"));
				if (!L) continue;
				const FVector P = Center + ActorQ.RotateVector(*L);
				const FVector Aim = Center + ActorQ.RotateVector(TO ? *TO : FVector::ZeroVector);
				FRotator Rot;
				if (R && !R->IsNearlyZero()) Rot = (ActorQ * R->Quaternion()).Rotator();
				else { Rot = (Aim - P).Rotation(); Rot.Roll = Roll ? *Roll : 0.f; }
				const FColor Blue(70, 140, 255);
				DrawDebugCamera(W, P, Rot, Fov && *Fov > 1 ? *Fov : 60.f, 2.f, Blue);
				DrawDebugLine(W, P, Aim, FColor(70, 140, 255, 90));
				if (bLog) Said.Add(FString::Printf(TEXT("camera #%d at %s aim %s fov %.0f"), Id ? *Id : 0, *L->ToCompactString(),
					*Rot.ToCompactString(), Fov ? *Fov : 0.f));
			}
		}
		else if (E.Notify && T >= S && T < S + 0.12f && IsA(E.Notify.Get(), TEXT("AN_PlaySound")))
		{
			const FName* Bone = Prop<FName>(E.Notify.Get(), TEXT("bone"));
			const FVector P = Bone && C->DoesSocketExist(*Bone) ? C->GetSocketLocation(*Bone) : Center + FVector(0, 0, D ? D->CapHH : 88.f);
			DrawDebugSphere(W, P, 6, 6, FColor::Yellow, false, -1.f, SDPG_Foreground);
			if (bLog) Said.Add(TEXT("sound ") + PropText(E.Notify.Get(), TEXT("SoundName")));
		}
	}
}

static bool Tick(float)
{
	const int32 Mode = CVarOverlay.GetValueOnGameThread();
	if (Mode <= 0) return true;
	const bool bLog = Mode >= 2 && FPlatformTime::Seconds() - GLastLog > 0.25;
	for (TObjectIterator<USkeletalMeshComponent> It; It; ++It)
	{
		USkeletalMeshComponent* C = *It;
		UWorld* W = C->GetWorld();
		if (!W || W->WorldType != EWorldType::EditorPreview || !C->IsRegistered() || C->HasAnyFlags(RF_ClassDefaultObject)) continue;
		UAnimSingleNodeInstance* I = C->GetSingleNodeInstance();
		UAnimSequenceBase* A = I ? Cast<UAnimSequenceBase>(I->GetCurrentAsset()) : nullptr;
		if (!A) continue;
		float T = I->GetCurrentTime();
		if (const FAnimMontageInstance* MI = Cast<UAnimMontage>(A) ? I->GetActiveMontageInstance() : nullptr) T = MI->GetPosition();
		TArray<FString> Said;
		DrawOne(C, A, T, Data(FighterOf(A->GetPathName())), bLog, Said);
		if (bLog)
		{
			GLastLog = FPlatformTime::Seconds();
			UE_LOG(LogTemp, Log, TEXT("AJDev overlay: %s t=%.3f %s"), *A->GetName(), T, *FString::Join(Said, TEXT(" | ")));
		}
	}
	return true;
}

// ajdev.PreviewAt <seconds>: pause every animation preview at that time (handy for checking one frame exactly)
static FAutoConsoleCommand GPreviewAt(TEXT("ajdev.PreviewAt"),
	TEXT("ajdev.PreviewAt <seconds>: pause every open animation preview at that time"),
	FConsoleCommandWithArgsDelegate::CreateLambda([](const TArray<FString>& Args)
	{
		const float T = Args.Num() ? FCString::Atof(*Args[0]) : 0.f;
		for (TObjectIterator<USkeletalMeshComponent> It; It; ++It)
		{
			UWorld* W = It->GetWorld();
			UAnimSingleNodeInstance* I = W && W->WorldType == EWorldType::EditorPreview ? It->GetSingleNodeInstance() : nullptr;
			if (!I || !I->GetCurrentAsset()) continue;
			I->SetPlaying(false);
			I->SetPosition(T, false);
			UE_LOG(LogTemp, Log, TEXT("AJDev preview: %s paused at %.3f"), *I->GetCurrentAsset()->GetName(), T);
		}
	}));

void Start() { GTick = FTSTicker::GetCoreTicker().AddTicker(FTickerDelegate::CreateStatic(&Tick)); }
void Stop() { FTSTicker::GetCoreTicker().RemoveTicker(GTick); GData.Reset(); }
}
