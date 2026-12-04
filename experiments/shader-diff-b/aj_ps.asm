dcl_global_flags 0x1
dcl_constantbuffer cb0[193].xyzw
dcl_constantbuffer cb1[38].xyzw
dcl_constantbuffer cb2[2].xyzw
dcl_input_ps v3.xyz
dcl_input_ps_siv v4.xyz, 1
dcl_output o0
dcl_output o1
dcl_output o2
dcl_output o3
dcl_output o5
dcl_temps 6
add r0.xyz, -cb2[0].xyzx, cb2[1].xyzx
mul r0.xyz, r0.xyzx, cb2[0].wwww
add r0.xyz, r0.xyzx, cb2[0].xyzx
max r0.xyz, r0.xyzx, l(0,0,0,0)
lt r0.w, l(0), cb0[148].x
if r0.w
mul r1, v4.xxxx, cb0[44].xyzw
mul r2, v4.yyyy, cb0[45].xyzw
add r1, r1.xyzw, r2.xyzw
mul r2, v4.zzzz, cb0[46].xyzw
add r1, r1.xyzw, r2.xyzw
add r1, r1.xyzw, cb0[47].xyzw
div r1.xyz, r1.xyzx, r1.wwww
add r2.xyz, r1.xyzx, -cb0[112].xyzx
mad r3.xyz, cb0[109].xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0), r2.xyzx
mad r4.xyz, -cb0[109].xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0), r3.xyzx
add r2.xyz, r2.xyzx, -r4.xyzx
mul r4.xyz, cb1[23].xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0)
add r5.xyz, r4.xyzx, cb1[24].xyzx
add r4.xyz, -r4.xyzx, r5.xyzx
add r4.xyz, -r4.xyzx, cb1[24].xyzx
add r5.xyz, r3.xyzx, -r5.xyzx
add r4.xyz, r2.xyzx, -r4.xyzx
add r4.xyz, r4.xyzx, r5.xyzx
add r5.x, cb1[22].w, l(1)
add r5.y, cb1[31].w, l(1)
add r5.z, cb1[32].w, l(1)
lt r4.xyz, r5.xyzx, |r4.xyzx|
or r0.w, r4.y, r4.x
or r0.w, r4.z, r0.w
if r0.w
mul r3.xyz, r3.xyzx, l(1.52588e-05,1.52588e-05,1.52588e-05,0)
mul r2.xyz, r2.xyzx, l(1.52588e-05,1.52588e-05,1.52588e-05,0)
frc r3.xyz, r3.xyzx
frc r2.xyz, r2.xyzx
add r2.xyz, r2.xyzx, r3.xyzx
frc r2.xyz, r2.xyzx
mul r2.xyz, r2.xyzx, l(65536,65536,65536,0)
dp3 r0.w, r2.xyzx, l(0.001154,0.001154,0.001154,0)
frc r0.w, r0.w
lt r0.w, l(0.5), r0.w
movc r0.xyz, r0.wwww, l(0,1,1,0), l(1,1,0,0)
else 
lt r0.w, l(0), cb1[37].z
add r1.xyz, r1.xyzx, -v3.xyzx
max r1.y, |r1.z|, |r1.y|
max r1.x, r1.y, |r1.x|
add r1.x, r1.x, -cb1[37].z
mul r1.x, |r1.x|, l(20)
min r1.x, r1.x, l(1)
add r1.x, -r1.x, l(1)
mul r1.xyz, r1.xxxx, l(1,0,1,0)
movc r0.xyz, r0.wwww, r1.xyzx, r0.xyzx
endif 
endif 
mul r0.xyz, r0.xyzx, cb0[143].zzzz
mov r1.w, l(0)
min r1.xyz, r0.xyzx, l(32256,32256,32256,0)
and r0.x, cb1[0].x, l(5.87747e-39)
eq r0.y, cb0[192].w, l(0)
movc r2, r0.yyyy, l(0,0,0,1), r1.xyzw
movc o0, r0.xxxx, r2.xyzw, r1.xyzw
mov o1, l(0,0,0,0)
mov o2, l(0,0,0,0)
mov o3, l(0,0,0,0)
mov o5, l(0,0,0,0)
ret 
