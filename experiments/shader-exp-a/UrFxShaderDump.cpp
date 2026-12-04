#include "UrFxBuilder.h"
#include "Shader.h"
#include "VertexFactory.h"
#include "ShaderParameterMetadata.h"
#include "RHIDefinitions.h"
#include "RHIResources.h"
#include "Misc/FileHelper.h"
#include "HAL/FileManager.h"

static const TCHAR* UbBaseTypeName(EUniformBufferBaseType T)
{
	switch (T)
	{
	case UBMT_INVALID: return TEXT("INVALID"); case UBMT_BOOL: return TEXT("BOOL"); case UBMT_INT32: return TEXT("INT32");
	case UBMT_UINT32: return TEXT("UINT32"); case UBMT_FLOAT32: return TEXT("FLOAT32"); case UBMT_TEXTURE: return TEXT("TEXTURE");
	case UBMT_SRV: return TEXT("SRV"); case UBMT_UAV: return TEXT("UAV"); case UBMT_SAMPLER: return TEXT("SAMPLER");
	case UBMT_RDG_TEXTURE: return TEXT("RDG_TEXTURE"); case UBMT_RDG_TEXTURE_ACCESS: return TEXT("RDG_TEXTURE_ACCESS");
	case UBMT_RDG_TEXTURE_ACCESS_ARRAY: return TEXT("RDG_TEXTURE_ACCESS_ARRAY"); case UBMT_RDG_TEXTURE_SRV: return TEXT("RDG_TEXTURE_SRV");
	case UBMT_RDG_TEXTURE_UAV: return TEXT("RDG_TEXTURE_UAV"); case UBMT_RDG_BUFFER_ACCESS: return TEXT("RDG_BUFFER_ACCESS");
	case UBMT_RDG_BUFFER_ACCESS_ARRAY: return TEXT("RDG_BUFFER_ACCESS_ARRAY"); case UBMT_RDG_BUFFER_SRV: return TEXT("RDG_BUFFER_SRV");
	case UBMT_RDG_BUFFER_UAV: return TEXT("RDG_BUFFER_UAV"); case UBMT_RDG_UNIFORM_BUFFER: return TEXT("RDG_UNIFORM_BUFFER");
	case UBMT_NESTED_STRUCT: return TEXT("NESTED_STRUCT"); case UBMT_INCLUDED_STRUCT: return TEXT("INCLUDED_STRUCT");
	case UBMT_REFERENCED_STRUCT: return TEXT("REFERENCED_STRUCT"); case UBMT_RENDER_TARGET_BINDING_SLOTS: return TEXT("RENDER_TARGET_BINDING_SLOTS");
	default: return TEXT("OTHER");
	}
}

static const TCHAR* UseCaseName(FShaderParametersMetadata::EUseCase U)
{
	switch (U)
	{
	case FShaderParametersMetadata::EUseCase::ShaderParameterStruct: return TEXT("ShaderParameterStruct");
	case FShaderParametersMetadata::EUseCase::UniformBuffer: return TEXT("UniformBuffer");
	case FShaderParametersMetadata::EUseCase::DataDrivenUniformBuffer: return TEXT("DataDriven");
	default: return TEXT("?");
	}
}

// one row per member: struct, var, struct_size, usecase, member, shader_type, base_type, precision, rows, cols, elems,
// offset, substruct. Nested struct types are dumped as their own structs (once each).
static void DumpStruct(const FShaderParametersMetadata* S, TSet<const FShaderParametersMetadata*>& Done, FString& Out, int32& N)
{
	if (!S || Done.Contains(S)) return;
	Done.Add(S); ++N;
	for (const FShaderParametersMetadata::FMember& M : S->GetMembers())
	{
		const FShaderParametersMetadata* C = M.GetStructMetadata();
		Out += FString::Printf(TEXT("%s\t%s\t%u\t%s\t%s\t%s\t%s\t%d\t%u\t%u\t%u\t%u\t%s\n"), S->GetStructTypeName(),
			S->GetShaderVariableName() ? S->GetShaderVariableName() : TEXT(""), S->GetSize(), UseCaseName(S->GetUseCase()),
			M.GetName(), M.GetShaderType() ? M.GetShaderType() : TEXT(""), UbBaseTypeName(M.GetBaseType()), (int32)M.GetPrecision(),
			M.GetNumRows(), M.GetNumColumns(), M.GetNumElements(), M.GetOffset(), C ? C->GetStructTypeName() : TEXT(""));
	}
	for (const FShaderParametersMetadata::FMember& M : S->GetMembers()) DumpStruct(M.GetStructMetadata(), Done, Out, N);
}

FString UUrFxBuilder::DumpShaderTables(const FString& OutDir)
{
	IFileManager::Get().MakeDirectory(*OutDir, true);
	int32 NUb = 0, NSt = 0, NVf = 0;
	FString Ub = TEXT("struct\tvar\tstruct_size\tusecase\tmember\tshader_type\tbase_type\tprecision\trows\tcols\telems\toffset\tsubstruct\n");
	TSet<const FShaderParametersMetadata*> Done;
	for (TLinkedList<FShaderParametersMetadata*>::TIterator It(FShaderParametersMetadata::GetStructList()); It; It.Next())
		DumpStruct(*It, Done, Ub, NUb);
	FString St = TEXT("type_name\tkind\tsource_file\tfunction_name\tfrequency\n");
	static const TCHAR* Kinds[] = { TEXT("Global"), TEXT("Material"), TEXT("MeshMaterial"), TEXT("Niagara"), TEXT("OCIO"), TEXT("ComputeKernel") };
	for (TLinkedList<FShaderType*>::TIterator It(FShaderType::GetTypeList()); It; It.Next())
	{
		const FShaderType* T = *It; const uint32 K = (uint32)T->GetTypeForDynamicCast();
		St += FString::Printf(TEXT("%s\t%s\t%s\t%s\t%s\n"), T->GetName(), K < 6 ? Kinds[K] : TEXT("?"), T->GetShaderFilename(),
			T->GetFunctionName(), GetShaderFrequencyString(T->GetFrequency(), false)); ++NSt;
	}
	FString Vf = TEXT("vf_name\tshader_file\n");
	for (TLinkedList<FVertexFactoryType*>::TIterator It(FVertexFactoryType::GetTypeList()); It; It.Next())
	{
		Vf += FString::Printf(TEXT("%s\t%s\n"), (*It)->GetName(), (*It)->GetShaderFilename()); ++NVf;
	}
	FFileHelper::SaveStringToFile(Ub, *(OutDir / TEXT("ub.tsv")), FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM);
	FFileHelper::SaveStringToFile(St, *(OutDir / TEXT("shadertypes.tsv")), FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM);
	FFileHelper::SaveStringToFile(Vf, *(OutDir / TEXT("vf.tsv")), FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM);
	return FString::Printf(TEXT("ub structs %d, shader types %d, vertex factories %d"), NUb, NSt, NVf);
}
