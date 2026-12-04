   142a7a9a7:	mov    rcx,QWORD PTR [r14+0x48]
   142a7a9ab:	mov    r13,QWORD PTR [rax+rbp*8]
   142a7a9af:	mov    eax,DWORD PTR [rcx+rbp*4]
   142a7a9b2:	mov    rsi,QWORD PTR [r13+0x10]
   142a7a9b6:	test   eax,eax
   142a7a9b8:	je     0x142a7aa04
   142a7a9ba:	lea    rdi,[rcx+rax*4]
   142a7a9be:	xorps  xmm6,xmm6
   142a7a9c1:	mov    ecx,DWORD PTR [rdi]
   142a7a9c3:	add    rdi,0x4
   142a7a9c7:	cvtss2sd xmm6,xmm7
   142a7a9cb:	nop    DWORD PTR [rax+rax*1+0x0]
   142a7a9d0:	mov    eax,ecx
   142a7a9d2:	shr    eax,0x8
   142a7a9d5:	movzx  eax,ax
   142a7a9d8:	mov    rdx,QWORD PTR [rsi+rax*8]
   142a7a9dc:	ucomisd xmm6,QWORD PTR [rdx+0x58]
   142a7a9e1:	je     0x142a7a9e8
   142a7a9e3:	movsd  QWORD PTR [rdx+0x58],xmm6
