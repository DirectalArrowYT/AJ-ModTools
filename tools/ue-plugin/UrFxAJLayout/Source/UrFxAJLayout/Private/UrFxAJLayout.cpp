// Editor-only experiment: with -AJLayout on the command line, rewrite the shader-parameter metadata of the uniform buffers
// that All's Justice's hero3 5.4.4 build extends (View, InstancedView, TranslucentBasePass) to AJ's member list/offsets/size
// so that materials cooked by this stock 5.4 editor read
// AJ's layout. Loads at PreDefault: UE 5.4 registers these structs lazily (FShaderParametersMetadataRegistration::CommitAll) and
// builds their layouts before any plugin phase we could use, so we rewrite the members/size and then rebuild the HLSL declaration,
// resource table and RHI layout. Never use an -AJLayout editor for interactive rendering: the C++ structs stay stock-sized.
#include "Modules/ModuleManager.h"
#include "Misc/CommandLine.h"
#include "Misc/Parse.h"
#include "ShaderParameterMetadata.h"

#include "AJLayoutTable.inl"

// Standard private-member access via explicit template instantiation (members are private in FShaderParametersMetadata).
template <typename Tag, typename Tag::Type M> struct TRob { friend typename Tag::Type Get(Tag) { return M; } };
struct FTagMembers { typedef TArray<FShaderParametersMetadata::FMember> FShaderParametersMetadata::* Type; friend Type Get(FTagMembers); };
struct FTagSize { typedef const uint32 FShaderParametersMetadata::* Type; friend Type Get(FTagSize); };
struct FTagLayout { typedef FUniformBufferLayoutRHIRef FShaderParametersMetadata::* Type; friend Type Get(FTagLayout); };
struct FTagRTC { typedef TArray<FUniformResourceEntry> FShaderParametersMetadata::* Type; friend Type Get(FTagRTC); };
struct FTagInitLayout { typedef void (FShaderParametersMetadata::*Type)(FRHIUniformBufferLayoutInitializer*); friend Type Get(FTagInitLayout); };
struct FTagInitDecl { typedef void (FShaderParametersMetadata::*Type)(); friend Type Get(FTagInitDecl); };
template struct TRob<FTagMembers, &FShaderParametersMetadata::Members>;
template struct TRob<FTagLayout, &FShaderParametersMetadata::Layout>;
template struct TRob<FTagRTC, &FShaderParametersMetadata::ResourceTableCache>;
template struct TRob<FTagInitLayout, &FShaderParametersMetadata::InitializeLayout>;
template struct TRob<FTagInitDecl, &FShaderParametersMetadata::InitializeUniformBufferDeclaration>;
template struct TRob<FTagSize, &FShaderParametersMetadata::Size>;

DEFINE_LOG_CATEGORY_STATIC(LogAJLayout, Log, All);

static bool PatchStruct(FShaderParametersMetadata* M, const FAJStruct& S)
{
	TArray<FShaderParametersMetadata::FMember>& Members = M->*Get(FTagMembers());
	TMap<FString, int32> Old;
	for (int32 i = 0; i < Members.Num(); ++i) Old.Add(Members[i].GetName(), i);
	TArray<FShaderParametersMetadata::FMember> New;
	int32 Added = 0, Moved = 0;
	for (int32 i = 0; i < S.Num; ++i)
	{
		const FAJMember& A = S.Members[i];
		if (const int32* Idx = Old.Find(A.Name))
		{
			const FShaderParametersMetadata::FMember& O = Members[*Idx];
			if (O.GetOffset() != A.Offset) ++Moved;
			New.Emplace(O.GetName(), O.GetShaderType(), O.GetFileLine(), A.Offset, O.GetBaseType(), O.GetPrecision(),
				O.GetNumRows(), O.GetNumColumns(), O.GetNumElements(), O.GetStructMetadata());
		}
		else
		{
			New.Emplace(A.Name, A.ShaderType, 0, A.Offset, (EUniformBufferBaseType)A.BaseType, (EShaderPrecisionModifier::Type)A.Precision,
				A.Rows, A.Cols, A.Elems, nullptr);
			++Added;
		}
	}
	if (New.Num() != S.Num || Old.Num() + Added != S.Num) { UE_LOG(LogAJLayout, Error, TEXT("%s: member mismatch (stock %d + new %d != aj %d)"), S.StructName, Old.Num(), Added, S.Num); return false; }
	const uint32 OldSize = M->GetSize();
	Members = MoveTemp(New);
	const_cast<uint32&>(M->*Get(FTagSize())) = S.Size;
	// Rebuild what InitializeAllUniformBufferStructs derived from the stock members: HLSL declaration + resource table, then RHI layout.
	(M->*Get(FTagRTC())).Empty();
	(M->*Get(FTagInitDecl()))();
	M->*Get(FTagLayout()) = nullptr;
	(M->*Get(FTagInitLayout()))(nullptr);
	UE_LOG(LogAJLayout, Display, TEXT("%s: layout rebuilt, ConstantBufferSize %u, resources %d"), S.StructName, M->GetLayout().ConstantBufferSize, M->GetLayout().Resources.Num());
	UE_LOG(LogAJLayout, Display, TEXT("%s: size %u -> %u, %d members added, %d moved"), S.StructName, OldSize, S.Size, Added, Moved);
	return true;
}

class FUrFxAJLayoutModule : public IModuleInterface
{
public:
	virtual void StartupModule() override
	{
		if (!FParse::Param(FCommandLine::Get(), TEXT("AJLayout"))) return;
		int32 Done = 0;
		for (TLinkedList<FShaderParametersMetadata*>::TIterator It(FShaderParametersMetadata::GetStructList()); It; It.Next())
			for (const FAJStruct& S : GAJStructs)
				if (FCString::Strcmp((*It)->GetStructTypeName(), S.StructName) == 0 && PatchStruct(*It, S)) ++Done;
		if (Done == (int32)UE_ARRAY_COUNT(GAJStructs))
		{
			UE_LOG(LogAJLayout, Display, TEXT("AJLayout: patched %d/%d uniform buffer structs"), Done, Done);
		}
		else
		{
			UE_LOG(LogAJLayout, Fatal, TEXT("AJLayout: patched only %d/%d uniform buffer structs - refusing to cook with a partial AJ layout"), Done, (int32)UE_ARRAY_COUNT(GAJStructs));
		}
	}
};
IMPLEMENT_MODULE(FUrFxAJLayoutModule, UrFxAJLayout)
