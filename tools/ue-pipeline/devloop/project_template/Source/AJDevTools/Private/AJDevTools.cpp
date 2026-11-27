#include "Modules/ModuleManager.h"
#include "AJDevOverlay.h"

class FAJDevToolsModule : public IModuleInterface
{
public:
	virtual void StartupModule() override { AJDevOverlay::Start(); }
	virtual void ShutdownModule() override { AJDevOverlay::Stop(); }
};

IMPLEMENT_MODULE(FAJDevToolsModule, AJDevTools);
