#include "MontageBuilder.h"
#include "Animation/AnimMontage.h"
#include "Animation/AnimSequence.h"
#include "Animation/Skeleton.h"
#include "Engine/SkeletalMesh.h"
#include "ReferenceSkeleton.h"
#include "Animation/AnimNotifies/AnimNotify.h"
#include "Animation/AnimNotifies/AnimNotifyState.h"
#include "Dom/JsonObject.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Misc/FileHelper.h"
#include "UObject/Package.h"
#include "UObject/SavePackage.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "UObject/UObjectIterator.h"

namespace
{
	FString Log;

	// "/Game/Effect/PlNN/P_x.0" + "ParticleSystem'P_x'" -> "/Game/Effect/PlNN/P_x.P_x"
	FString RefToPath(const TSharedPtr<FJsonObject>& Ref)
	{
		FString P = Ref->GetStringField(TEXT("ObjectPath"));
		FString N = Ref->GetStringField(TEXT("ObjectName"));
		int32 Dot;
		if (P.FindLastChar('.', Dot)) P = P.Left(Dot);
		if (P.StartsWith(TEXT("HeroGame/Content/"))) P = TEXT("/Game/") + P.Mid(17);
		int32 Q1, Q2;
		if (N.FindChar('\'', Q1) && N.FindLastChar('\'', Q2) && Q2 > Q1) N = N.Mid(Q1 + 1, Q2 - Q1 - 1);
		int32 Colon;
		if (N.FindLastChar(':', Colon)) N = N.Mid(Colon + 1);
		return P + TEXT(".") + N;
	}

	UClass* FindClassByName(const FString& Name)
	{
		for (TObjectIterator<UClass> It; It; ++It)
			if (It->GetName() == Name && It->GetOutermost()->GetName().StartsWith(TEXT("/Script/")))
				return *It;
		return nullptr;
	}

	bool SetValue(FProperty* Prop, void* Addr, const TSharedPtr<FJsonValue>& V, const TMap<FString, FString>& Remap, const FString& Ctx);

	bool SetStruct(UScriptStruct* S, void* Addr, const TSharedPtr<FJsonObject>& Obj, const TMap<FString, FString>& Remap, const FString& Ctx)
	{
		bool Ok = true;
		for (const auto& KV : Obj->Values)
		{
			FProperty* P = S->FindPropertyByName(*KV.Key);
			if (!P && KV.Key == TEXT("Hex")) continue; // CUE4Parse adds a Hex string next to FLinearColor/FColor values
			if (!P) { Log += FString::Printf(TEXT("  skip %s.%s (no such field)\n"), *Ctx, *KV.Key); continue; }
			Ok &= SetValue(P, P->ContainerPtrToValuePtr<void>(Addr), KV.Value, Remap, Ctx + TEXT(".") + KV.Key);
		}
		return Ok;
	}

	bool SetValue(FProperty* Prop, void* Addr, const TSharedPtr<FJsonValue>& V, const TMap<FString, FString>& Remap, const FString& Ctx)
	{
		if (FBoolProperty* B = CastField<FBoolProperty>(Prop)) { B->SetPropertyValue(Addr, V->AsBool()); return true; }
		if (FFloatProperty* F = CastField<FFloatProperty>(Prop)) { F->SetPropertyValue(Addr, (float)V->AsNumber()); return true; }
		if (FDoubleProperty* D = CastField<FDoubleProperty>(Prop)) { D->SetPropertyValue(Addr, V->AsNumber()); return true; }
		if (FIntProperty* I = CastField<FIntProperty>(Prop)) { I->SetPropertyValue(Addr, (int32)V->AsNumber()); return true; }
		if (FNameProperty* N = CastField<FNameProperty>(Prop)) { N->SetPropertyValue(Addr, FName(*V->AsString())); return true; }
		if (FStrProperty* S = CastField<FStrProperty>(Prop)) { S->SetPropertyValue(Addr, V->AsString()); return true; }
		UEnum* Enum = nullptr; FNumericProperty* Under = nullptr;
		if (FEnumProperty* E = CastField<FEnumProperty>(Prop)) { Enum = E->GetEnum(); Under = E->GetUnderlyingProperty(); }
		else if (FByteProperty* By = CastField<FByteProperty>(Prop)) { Enum = By->Enum; Under = By; }
		if (Under)
		{
			if (V->Type == EJson::Number) { Under->SetIntPropertyValue(Addr, (int64)V->AsNumber()); return true; }
			const FString Str = V->AsString();
			FString Short = Str; int32 Pos = Str.Find(TEXT("::"));
			if (Pos != INDEX_NONE) Short = Str.Mid(Pos + 2);
			int64 Val = Enum ? Enum->GetValueByNameString(Short) : INDEX_NONE;
			if (Val == INDEX_NONE && Enum) Val = Enum->GetValueByNameString(Str);
			if (Val == INDEX_NONE) { Log += FString::Printf(TEXT("  ERROR enum %s=%s not found\n"), *Ctx, *Str); return false; }
			Under->SetIntPropertyValue(Addr, Val);
			return true;
		}
		if (FStructProperty* SP = CastField<FStructProperty>(Prop))
			return SetStruct(SP->Struct, Addr, V->AsObject(), Remap, Ctx);
		if (FArrayProperty* AP = CastField<FArrayProperty>(Prop))
		{
			FScriptArrayHelper H(AP, Addr);
			const TArray<TSharedPtr<FJsonValue>>& Arr = V->AsArray();
			H.Resize(Arr.Num());
			bool Ok = true;
			for (int32 i = 0; i < Arr.Num(); ++i) Ok &= SetValue(AP->Inner, H.GetRawPtr(i), Arr[i], Remap, Ctx + FString::Printf(TEXT("[%d]"), i));
			return Ok;
		}
		if (FObjectPropertyBase* OP = CastField<FObjectPropertyBase>(Prop))
		{
			if (V->IsNull()) { OP->SetObjectPropertyValue(Addr, nullptr); return true; }
			FString Path = RefToPath(V->AsObject());
			if (const FString* R = Remap.Find(Path)) Path = *R;
			UObject* O = LoadObject<UObject>(nullptr, *Path);
			if (!O) { Log += FString::Printf(TEXT("  ERROR %s: cannot load %s\n"), *Ctx, *Path); return false; }
			OP->SetObjectPropertyValue(Addr, O);
			return true;
		}
		Log += FString::Printf(TEXT("  ERROR %s: unhandled property type %s\n"), *Ctx, *Prop->GetClass()->GetName());
		return false;
	}

	float Num(const TSharedPtr<FJsonObject>& O, const TCHAR* K, float Def = 0.f)
	{
		double D; return O->TryGetNumberField(K, D) ? (float)D : Def;
	}
	// Rebuild Target's notifies from a CUE4Parse "Notifies" array. Notifies whose object refs can't be resolved are dropped.
	int32 ApplyNotifies(UAnimSequenceBase* Target, const TArray<TSharedPtr<FJsonValue>>& NotArr, TMap<FString, TSharedPtr<FJsonObject>>& ByName,
		const TMap<FString, FString>& ObjectPathRemap)
	{
		Target->Notifies.Reset();
		int32 MaxTrack = 0, Dropped = 0;
		for (const auto& NV : NotArr)
		{
			const TSharedPtr<FJsonObject> NJ = NV->AsObject();
			FAnimNotifyEvent Ev;
			Ev.NotifyName = FName(*NJ->GetStringField(TEXT("NotifyName")));
			Ev.TrackIndex = (int32)Num(NJ, TEXT("TrackIndex"));
			Ev.TriggerWeightThreshold = Num(NJ, TEXT("TriggerWeightThreshold"), ZERO_ANIMWEIGHT_THRESH);
			Ev.NotifyTriggerChance = Num(NJ, TEXT("NotifyTriggerChance"), 1.f);
			const float Time = FMath::Clamp(Num(NJ, TEXT("LinkValue")), 0.f, Target->GetPlayLength());
			Ev.Link(Target, Time, (int32)Num(NJ, TEXT("SlotIndex")));
			Ev.TriggerTimeOffset = GetTriggerTimeOffsetForType(Target->CalculateOffsetForNotify(Time));

			const TSharedPtr<FJsonObject>* NRef = nullptr; const TSharedPtr<FJsonObject>* SRef = nullptr;
			NJ->TryGetObjectField(TEXT("Notify"), NRef);
			NJ->TryGetObjectField(TEXT("NotifyStateClass"), SRef);
			const TSharedPtr<FJsonObject>* Ref = (NRef && (*NRef).IsValid()) ? NRef : ((SRef && (*SRef).IsValid()) ? SRef : nullptr);
			if (Ref)
			{
				FString ExpName = (*Ref)->GetStringField(TEXT("ObjectName"));
				int32 C; if (ExpName.FindLastChar(':', C)) ExpName = ExpName.Mid(C + 1);
				ExpName.RemoveFromEnd(TEXT("'"));
				TSharedPtr<FJsonObject>* Exp = ByName.Find(ExpName);
				if (!Exp) { Log += TEXT("  ERROR notify export missing ") + ExpName + TEXT("\n"); ++Dropped; continue; }
				const FString Type = (*Exp)->GetStringField(TEXT("Type"));
				UClass* Cls = FindClassByName(Type);
				if (!Cls) { Log += TEXT("  ERROR no stub class ") + Type + TEXT("\n"); ++Dropped; continue; }
				UObject* Obj = NewObject<UObject>(Target, Cls, *ExpName, RF_Public | RF_Transactional);
				bool bOk = true;
				const TSharedPtr<FJsonObject>* Props;
				if ((*Exp)->TryGetObjectField(TEXT("Properties"), Props))
					for (const auto& KV : (*Props)->Values)
					{
						FProperty* Pr = Cls->FindPropertyByName(*KV.Key);
						if (!Pr) { Log += FString::Printf(TEXT("  skip %s.%s (not on stub)\n"), *Type, *KV.Key); continue; }
						bOk &= SetValue(Pr, Pr->ContainerPtrToValuePtr<void>(Obj), KV.Value, ObjectPathRemap, Type + TEXT(".") + KV.Key);
					}
				if (!bOk) { Obj->Rename(nullptr, GetTransientPackage(), REN_DontCreateRedirectors | REN_NonTransactional); ++Dropped; continue; }
				if (UAnimNotifyState* NS = Cast<UAnimNotifyState>(Obj))
				{
					Ev.NotifyStateClass = NS;
					Ev.SetDuration(Num(NJ, TEXT("Duration")));
					Ev.EndLink.Link(Target, Time + Ev.GetDuration(), Ev.GetSlotIndex());
				}
				else Ev.Notify = Cast<UAnimNotify>(Obj);
			}
			MaxTrack = FMath::Max(MaxTrack, Ev.TrackIndex);
			Target->Notifies.Add(Ev);
		}
#if WITH_EDITORONLY_DATA
		Target->AnimNotifyTracks.Reset();
		for (int32 i = 0; i <= MaxTrack; ++i) Target->AnimNotifyTracks.Add(FAnimNotifyTrack(*FString::FromInt(i + 1), FLinearColor::White));
#endif
		return Dropped;
	}

	bool LoadExports(const FString& JsonFile, TArray<TSharedPtr<FJsonValue>>& Exports, TMap<FString, TSharedPtr<FJsonObject>>& ByName)
	{
		FString Text;
		if (!FFileHelper::LoadFileToString(Text, *JsonFile)) return false;
		if (!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Exports)) return false;
		for (const auto& E : Exports) ByName.Add(E->AsObject()->GetStringField(TEXT("Name")), E->AsObject());
		return true;
	}
}

FString UMontageBuilder::BuildMontageFromJson(const FString& JsonFile, const FString& SourceMontageName, const FString& OutPackagePath,
	const FString& SkeletonPath, const TMap<FString, FString>& SeqMap, const TMap<FString, FString>& ObjectPathRemap)
{
	Log.Reset();
	FString Text;
	if (!FFileHelper::LoadFileToString(Text, *JsonFile)) return TEXT("ERROR cannot read ") + JsonFile;
	TArray<TSharedPtr<FJsonValue>> Exports;
	if (!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Exports)) return TEXT("ERROR bad json ") + JsonFile;

	TMap<FString, TSharedPtr<FJsonObject>> ByName;
	TSharedPtr<FJsonObject> M;
	for (const auto& E : Exports)
	{
		TSharedPtr<FJsonObject> O = E->AsObject();
		ByName.Add(O->GetStringField(TEXT("Name")), O);
		if (O->GetStringField(TEXT("Type")) == TEXT("AnimMontage") && O->GetStringField(TEXT("Name")) == SourceMontageName) M = O;
	}
	if (!M) return TEXT("ERROR montage not in json");
	const TSharedPtr<FJsonObject> P = M->GetObjectField(TEXT("Properties"));

	USkeleton* Skel = LoadObject<USkeleton>(nullptr, *SkeletonPath);
	if (!Skel) return TEXT("ERROR skeleton");

	const FString AssetName = FPackageName::GetLongPackageAssetName(OutPackagePath);
	UPackage* Pkg = CreatePackage(*OutPackagePath);
	Pkg->FullyLoad();
	if (UObject* Old = StaticFindObject(UAnimMontage::StaticClass(), Pkg, *AssetName))
		Old->Rename(nullptr, GetTransientPackage(), REN_DontCreateRedirectors | REN_NonTransactional);
	UAnimMontage* Mon = NewObject<UAnimMontage>(Pkg, *AssetName, RF_Public | RF_Standalone);
	Mon->SetSkeleton(Skel);

	// Slots and segments
	Mon->SlotAnimTracks.Reset();
	for (const auto& STv : P->GetArrayField(TEXT("SlotAnimTracks")))
	{
		const TSharedPtr<FJsonObject> ST = STv->AsObject();
		FSlotAnimationTrack& Track = Mon->SlotAnimTracks.AddDefaulted_GetRef();
		Track.SlotName = FName(*ST->GetStringField(TEXT("SlotName")));
		for (const auto& SGv : ST->GetObjectField(TEXT("AnimTrack"))->GetArrayField(TEXT("AnimSegments")))
		{
			const TSharedPtr<FJsonObject> SG = SGv->AsObject();
			// A cooked montage can have a segment with no animation (its clip was left out of the cook). The game
			// keeps it as an empty span, so we do too: same timing, no reference.
			const TSharedPtr<FJsonObject>* Ref = nullptr;
			UAnimSequenceBase* Seq = nullptr;
			if (SG->TryGetObjectField(TEXT("AnimReference"), Ref) && Ref && Ref->IsValid())
			{
				FString SeqName = FPackageName::ObjectPathToObjectName(RefToPath(*Ref));
				const FString* NewPath = SeqMap.Find(SeqName);
				Seq = NewPath ? LoadObject<UAnimSequenceBase>(nullptr, **NewPath) : nullptr;
				if (!Seq) return TEXT("ERROR missing sequence ") + SeqName;
			}
			else
			{
				Log += TEXT("  empty segment kept (no clip in the cooked game)\n");
			}
			FAnimSegment Seg;
			Seg.SetAnimReference(Seq, false);
			Seg.StartPos = Num(SG, TEXT("StartPos"));
			Seg.AnimStartTime = Num(SG, TEXT("AnimStartTime"));
			Seg.AnimEndTime = Num(SG, TEXT("AnimEndTime"), Seq ? Seq->GetPlayLength() : 0.f);
			Seg.AnimPlayRate = Num(SG, TEXT("AnimPlayRate"), 1.f);
			Seg.LoopingCount = (int32)Num(SG, TEXT("LoopingCount"), 1.f);
			Track.AnimTrack.AnimSegments.Add(Seg);
		}
	}
	const float Length = Num(P, TEXT("SequenceLength"));
	Mon->SetCompositeLength(Length);

	// Blend settings
	const TSharedPtr<FJsonObject>* BI; if (P->TryGetObjectField(TEXT("BlendIn"), BI)) Mon->BlendIn.SetBlendTime(Num(*BI, TEXT("BlendTime"), 0.25f));
	const TSharedPtr<FJsonObject>* BO; if (P->TryGetObjectField(TEXT("BlendOut"), BO)) Mon->BlendOut.SetBlendTime(Num(*BO, TEXT("BlendTime"), 0.25f));
	Mon->BlendOutTriggerTime = Num(P, TEXT("BlendOutTriggerTime"), -1.f);

	// Sections
	Mon->CompositeSections.Reset();
	for (const auto& CSv : P->GetArrayField(TEXT("CompositeSections")))
	{
		const TSharedPtr<FJsonObject> CS = CSv->AsObject();
		FCompositeSection Sec;
		Sec.SectionName = FName(*CS->GetStringField(TEXT("SectionName")));
		Sec.NextSectionName = FName(*CS->GetStringField(TEXT("NextSectionName")));
		Sec.Link(Mon, Num(CS, TEXT("LinkValue"), Num(CS, TEXT("SegmentBeginTime"))), (int32)Num(CS, TEXT("SlotIndex")));
		Mon->CompositeSections.Add(Sec);
	}

	// Notifies
	const TArray<TSharedPtr<FJsonValue>>* NotArr;
	if (P->TryGetArrayField(TEXT("Notifies"), NotArr)) ApplyNotifies(Mon, *NotArr, ByName, ObjectPathRemap);
	else Mon->Notifies.Reset();
	Mon->RefreshCacheData();
	Mon->PostEditChange();
	Mon->MarkPackageDirty();
	FAssetRegistryModule::AssetCreated(Mon);

	FSavePackageArgs Args; Args.TopLevelFlags = RF_Public | RF_Standalone;
	const FString File = FPackageName::LongPackageNameToFilename(OutPackagePath, FPackageName::GetAssetPackageExtension());
	if (!UPackage::SavePackage(Pkg, Mon, *File, Args)) return TEXT("ERROR save failed\n") + Log;
	return FString::Printf(TEXT("ok %s notifies=%d sections=%d len=%.3f\n"), *OutPackagePath, Mon->Notifies.Num(), Mon->CompositeSections.Num(), Length) + Log;
}

FString UMontageBuilder::AddSequenceNotifiesFromJson(const FString& JsonFile, const FString& SequencePath, const TMap<FString, FString>& ObjectPathRemap)
{
	Log.Reset();
	TArray<TSharedPtr<FJsonValue>> Exports; TMap<FString, TSharedPtr<FJsonObject>> ByName;
	if (!LoadExports(JsonFile, Exports, ByName)) return TEXT("ERROR cannot read ") + JsonFile;
	TSharedPtr<FJsonObject> S;
	for (const auto& E : Exports) if (E->AsObject()->GetStringField(TEXT("Type")) == TEXT("AnimSequence")) { S = E->AsObject(); break; }
	if (!S) return TEXT("ERROR no AnimSequence in json");
	UAnimSequence* Seq = LoadObject<UAnimSequence>(nullptr, *SequencePath);
	if (!Seq) return TEXT("ERROR cannot load ") + SequencePath;
	const TArray<TSharedPtr<FJsonValue>>* NotArr;
	if (!S->GetObjectField(TEXT("Properties"))->TryGetArrayField(TEXT("Notifies"), NotArr)) return TEXT("ok 0 notifies");
	Seq->Modify();
	const int32 Dropped = ApplyNotifies(Seq, *NotArr, ByName, ObjectPathRemap);
	Seq->RefreshCacheData();
	Seq->PostEditChange();
	Seq->MarkPackageDirty();
	return FString::Printf(TEXT("ok notifies=%d dropped=%d\n"), Seq->Notifies.Num(), Dropped) + Log;
}

FString UMontageBuilder::SetMontageSlot(const FString& MontagePath, const FString& SlotName)
{
	UAnimMontage* Mon = LoadObject<UAnimMontage>(nullptr, *MontagePath);
	if (!Mon) return TEXT("ERROR cannot load ") + MontagePath;
	Mon->Modify();
	for (FSlotAnimationTrack& T : Mon->SlotAnimTracks) T.SlotName = FName(*SlotName);
	Mon->PostEditChange();
	Mon->MarkPackageDirty();
	return TEXT("ok");
}

FString UMontageBuilder::GetSkeletonGuid(const FString& SkeletonPath)
{
	USkeleton* Skel = LoadObject<USkeleton>(nullptr, *SkeletonPath);
	if (!Skel) return FString();
	const FGuid G = Skel->GetGuid();
	return FString::Printf(TEXT("%08X-%08X-%08X-%08X"), G.A, G.B, G.C, G.D);
}

FString UMontageBuilder::SetPreviewMesh(const FString& AnimAssetPath, const FString& MeshPath)
{
	UAnimationAsset* A = LoadObject<UAnimationAsset>(nullptr, *AnimAssetPath);
	USkeletalMesh* M = LoadObject<USkeletalMesh>(nullptr, *MeshPath);
	if (!A || !M) return FString::Printf(TEXT("ERROR can't load %s"), A ? *MeshPath : *AnimAssetPath);
	if (A->GetPreviewMesh() == M) return FString();
	A->SetPreviewMesh(M, true);
	UPackage* Pkg = A->GetOutermost();
	FSavePackageArgs Args;
	Args.TopLevelFlags = RF_Public | RF_Standalone;
	const FString File = FPackageName::LongPackageNameToFilename(Pkg->GetName(), FPackageName::GetAssetPackageExtension());
	return UPackage::SavePackage(Pkg, A, *File, Args) ? FString() : FString::Printf(TEXT("ERROR save failed %s"), *AnimAssetPath);
}

FString UMontageBuilder::GetSkeletonBones(const FString& SkeletonPath)
{
	USkeleton* Skel = LoadObject<USkeleton>(nullptr, *SkeletonPath);
	if (!Skel) return TEXT("ERROR cannot load ") + SkeletonPath;
	const TArray<FMeshBoneInfo>& Info = Skel->GetReferenceSkeleton().GetRawRefBoneInfo();
	FString Out;
	for (int32 i = 0; i < Info.Num(); ++i)
		Out += FString::Printf(TEXT("%d\t%s\t%d\n"), i, *Info[i].Name.ToString(), Info[i].ParentIndex);
	return Out;
}

FString UMontageBuilder::AppendSkeletonBones(const FString& SkeletonPath, const FString& SpecFile)
{
	USkeleton* Skel = LoadObject<USkeleton>(nullptr, *SkeletonPath);
	if (!Skel) return TEXT("ERROR cannot load ") + SkeletonPath;
	TArray<FString> Lines;
	if (!FFileHelper::LoadFileToStringArray(Lines, *SpecFile)) return TEXT("ERROR cannot read ") + SpecFile;

	const FReferenceSkeleton& Have = Skel->GetReferenceSkeleton();
	// A transient mesh carries the skeleton's bones plus the missing registry bones; MergeAllBonesToBoneTree then adds
	// the mesh bones the skeleton lacks, in mesh order (= registry order), the same path a mesh import takes.
	USkeletalMesh* Carrier = NewObject<USkeletalMesh>(GetTransientPackage(), NAME_None, RF_Transient);
	Carrier->SetSkeleton(Skel);
	Carrier->SetRefSkeleton(Have);
	int32 Added = 0;
	{
		FReferenceSkeletonModifier Mod(Carrier->GetRefSkeleton(), Skel);
		for (const FString& L : Lines)
		{
			if (L.TrimStartAndEnd().IsEmpty()) continue;
			TArray<FString> Col;
			L.ParseIntoArray(Col, TEXT("\t"), false);
			TArray<FString> V;
			if (Col.Num() == 3) Col[2].ParseIntoArrayWS(V);
			if (Col.Num() != 3 || V.Num() != 10) return TEXT("ERROR bad spec line: ") + L;
			const FName Name(*Col[0]), Parent(*Col[1]);
			const int32 ParentIdx = Mod.FindBoneIndex(Parent);
			if (ParentIdx == INDEX_NONE) return FString::Printf(TEXT("ERROR %s: parent %s not found"), *Col[0], *Col[1]);
			const int32 Existing = Have.FindRawBoneIndex(Name);
			if (Existing != INDEX_NONE)
			{
				const int32 P = Have.GetRawParentIndex(Existing);
				if (P == INDEX_NONE || Have.GetBoneName(P) != Parent)
					return FString::Printf(TEXT("ERROR %s is already in the skeleton with another parent"), *Col[0]);
				continue;
			}
			double F[10];
			for (int32 k = 0; k < 10; ++k) F[k] = FCString::Atod(*V[k]);
			const FTransform Rest(FQuat(F[3], F[4], F[5], F[6]), FVector(F[0], F[1], F[2]), FVector(F[7], F[8], F[9]));
			Mod.Add(FMeshBoneInfo(Name, Col[0], ParentIdx), Rest);
			++Added;
		}
	}
	if (!Added) return TEXT("ok added=0");
	const int32 Before = Have.GetRawBoneNum();
	Skel->Modify();
	if (!Skel->MergeAllBonesToBoneTree(Carrier, false)) return TEXT("ERROR MergeAllBonesToBoneTree refused the bones");
	if (Skel->GetReferenceSkeleton().GetRawBoneNum() != Before + Added)
		return FString::Printf(TEXT("ERROR merge added %d bones, expected %d"), Skel->GetReferenceSkeleton().GetRawBoneNum() - Before, Added);
	Skel->MarkPackageDirty();
	UPackage* Pkg = Skel->GetOutermost();
	FSavePackageArgs Args;
	Args.TopLevelFlags = RF_Public | RF_Standalone;
	const FString File = FPackageName::LongPackageNameToFilename(Pkg->GetName(), FPackageName::GetAssetPackageExtension());
	if (!UPackage::SavePackage(Pkg, Skel, *File, Args)) return TEXT("ERROR save failed ") + SkeletonPath;
	return FString::Printf(TEXT("ok added=%d"), Added);
}
