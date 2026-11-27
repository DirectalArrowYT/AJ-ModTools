	// ajdev: show the effect in the montage / animation editor (the game has its own code; this never ships)
	virtual void Notify(USkeletalMeshComponent* MeshComp, UAnimSequenceBase* Animation, const FAnimNotifyEventReference& EventReference) override;
	// ajdev: readable label on the notify track (editor only)
	virtual FString GetNotifyName_Implementation() const override;
