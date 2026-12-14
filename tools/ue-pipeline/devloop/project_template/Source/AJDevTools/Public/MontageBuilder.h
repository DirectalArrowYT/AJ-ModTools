#pragma once
#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "MontageBuilder.generated.h"

UCLASS()
class AJDEVTOOLS_API UMontageBuilder : public UBlueprintFunctionLibrary
{
	GENERATED_BODY()
public:
	// Build an AnimMontage from a CUE4Parse json dump of a cooked montage.
	// SeqMap: OJ2 sequence name -> new sequence object path. Returns a log string ("ERROR ..." on failure).
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString BuildMontageFromJson(const FString& JsonFile, const FString& SourceMontageName, const FString& OutPackagePath,
		const FString& SkeletonPath, const TMap<FString, FString>& SeqMap, const TMap<FString, FString>& ObjectPathRemap);

	// Replace an AnimSequence's notifies with the ones in a CUE4Parse json dump of the source sequence (caller saves).
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString AddSequenceNotifiesFromJson(const FString& JsonFile, const FString& SequencePath, const TMap<FString, FString>& ObjectPathRemap);

	// Point every slot track of a montage at SlotName (caller saves).
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString SetMontageSlot(const FString& MontagePath, const FString& SlotName);

	// The skeleton's GUID as A-B-C-D (four hex uint32, the form CUE4Parse prints), "" if it can't be loaded.
	// ajdev.py swaps it for the game skeleton's GUID in cooked files.
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString GetSkeletonGuid(const FString& SkeletonPath);

	// Make an animation asset (sequence or montage) preview on MeshPath instead of whatever mesh shares its skeleton.
	// Saves the asset. Returns "" or "ERROR ...".
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString SetPreviewMesh(const FString& AnimAssetPath, const FString& MeshPath);

	// The skeleton's raw reference bones, one "index\tname\tparent index\n" line each, or "ERROR ...".
	// ajdev_skeleton_sync.py compares it with the shared-skeleton bone registry.
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString GetSkeletonBones(const FString& SkeletonPath);

	// Append the bones in SpecFile (lines "name\tparent name\ttx ty tz qx qy qz qw sx sy sz", registry order) that the
	// skeleton lacks, at the end, in file order, and save the skeleton. A bone that is already there must have the same
	// parent. Returns "ok added=N" or "ERROR ...".
	UFUNCTION(BlueprintCallable, Category = "AJDev")
	static FString AppendSkeletonBones(const FString& SkeletonPath, const FString& SpecFile);
};
