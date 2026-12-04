dcl_global_flags 0x1
dcl_constantbuffer cb0[1].xyzw
dcl_constantbuffer cb1[113].xyzw
dcl_constantbuffer cb2[6].xyzw
dcl_constantbuffer cb3[11].xyzw
dcl_resource t0, 21845
dcl_input v0.xyz
dcl_input v1.xyz
dcl_input v2
dcl_input v4.xy
dcl_input_sgv v5.x, 6
dcl_output o0
dcl_output o1
dcl_output o2.xyz
dcl_output_siv o3, 1
dcl_temps 12
div r0.xyz, cb2[1].xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0)
round_ne r0.xyz, r0.xyzx
mad r1.xyz, r0.xyzx, l(-2.09715e+06,-2.09715e+06,-2.09715e+06,0), cb2[1].xyzx
add r1.xyz, r1.xyzx, cb2[5].xyzx
mul r2.xyz, v0.xxxx, cb2[2].xyzx
mul r3.xyz, v0.yyyy, cb2[3].xyzx
add r2.xyz, r2.xyzx, r3.xyzx
mul r3.xyz, v0.zzzz, cb2[4].xyzx
add r2.xyz, r2.xyzx, r3.xyzx
add r2.xyz, r1.xyzx, r2.xyzx
add r0.xyz, r0.xyzx, cb3[9].xyzx
add r0.xyz, r0.xyzx, -cb1[109].xyzx
add r2.xyz, r2.xyzx, cb1[112].xyzx
mul r0.xyz, r0.xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0)
add r2.xyz, r2.xyzx, r0.xyzx
mul r0.w, v2.z, cb3[8].x
add r0.w, r0.w, cb3[8].y
add r3.xyz, -cb1[63].xyzx, cb1[65].xyzx
mul r3.xyz, r3.xyzx, cb3[6].wwww
add r3.xyz, r3.xyzx, cb1[63].xyzx
add r4.xyz, -cb1[62].xyzx, cb1[64].xyzx
mul r4.xyz, r4.xyzx, cb3[6].wwww
add r4.xyz, r4.xyzx, cb1[62].xyzx
add r5.xyz, -r3.xyzx, cb3[0].xyzx
mul r5.xyz, r5.xyzx, cb3[0].wwww
add r3.xyz, r3.xyzx, r5.xyzx
add r5.xyz, r4.xyzx, cb3[1].xyzx
mul r5.xyz, r5.xyzx, cb3[1].wwww
add r4.xyz, -r4.xyzx, r5.xyzx
add r5.xyz, -r2.zxyz, cb1[69].zxyz
dp3 r1.w, r5.yzxy, r5.yzxy
max r2.w, r1.w, l(1e-08)
rsq r2.w, r2.w
mul r5.xyz, r2.wwww, r5.xyzx
lt r2.w, l(0), cb3[6].x
if r2.w
mul r1.w, r1.w, cb3[6].y
add_sat r1.w, r1.w, -cb3[6].z
mul r6.xyz, r5.zxyz, l(1,0,0,0)
mul r7.xyz, r5.xyzx, l(0,1,0,0)
add r6.xyz, r6.xyzx, -r7.xyzx
dp3 r2.w, r6.xyzx, r6.xyzx
max r2.w, r2.w, l(1e-08)
rsq r2.w, r2.w
mul r6.xyz, r2.wwww, r6.xyzx
mul r7.xyz, r5.zxyz, r6.zxyz
mul r8.xyz, r5.xyzx, r6.yzxy
add r7.xyz, r7.xyzx, -r8.xyzx
add r6.xyz, -r3.xyzx, r6.xyzx
mul r6.xyz, r1.wwww, r6.xyzx
add r6.xyz, r3.xyzx, r6.xyzx
dp3 r2.w, r6.xyzx, r6.xyzx
rsq r2.w, r2.w
mul r6.xyz, r2.wwww, r6.xyzx
add r7.xyz, -r4.xyzx, r7.xyzx
mul r7.xyz, r1.wwww, r7.xyzx
add r7.xyz, r4.xyzx, r7.xyzx
dp3 r1.w, r7.xyzx, r7.xyzx
rsq r1.w, r1.w
mul r7.xyz, r1.wwww, r7.xyzx
else 
mul r8.xyz, v1.xxxx, cb2[2].xyzx
mul r9.xyz, v1.yyyy, cb2[3].xyzx
add r8.xyz, r8.xyzx, r9.xyzx
mul r9.xyz, v1.zzzz, cb2[4].xyzx
add r8.xyz, r8.xyzx, r9.xyzx
add r1.xyz, r1.xyzx, r8.xyzx
add r1.xyz, r1.xyzx, cb1[112].xyzx
add r0.xyz, r0.xyzx, r1.xyzx
add r0.xyz, -r0.xyzx, r2.xyzx
dp3 r1.x, r0.xyzx, r0.xyzx
max r1.x, r1.x, l(1e-08)
rsq r1.x, r1.x
mul r0.xyz, r0.xyzx, r1.xxxx
mul r1.xyz, r0.zxyz, r5.zxyz
mul r8.xyz, r0.yzxy, r5.xyzx
add r1.xyz, r1.xyzx, -r8.xyzx
dp3 r1.w, r1.xyzx, r1.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r1.xyz, r1.wwww, r1.xyzx
mul r8.xyz, r5.xyzx, cb3[0].yzxy
mul r9.xyz, r5.zxyz, cb3[0].zxyz
add r8.xyz, r8.xyzx, -r9.xyzx
dp3 r1.w, r8.xyzx, r8.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r8.xyz, r1.wwww, r8.xyzx
lt r9.xyz, l(0,0,0,0), cb3[2].yzwy
mul r10.xyz, r5.zxyz, l(1,0,0,0)
mul r11.xyz, r5.xyzx, l(0,1,0,0)
add r10.xyz, r10.xyzx, -r11.xyzx
dp3 r1.w, r10.xyzx, r10.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r10.xyz, r1.wwww, r10.xyzx
mul r11.xyz, r5.zxyz, r10.zxyz
mul r5.xyz, r5.xyzx, r10.yzxy
add r5.xyz, -r5.xyzx, r11.xyzx
movc r3.xyz, r9.zzzz, r10.xyzx, r3.xyzx
movc r4.xyz, r9.zzzz, r5.xyzx, r4.xyzx
movc r3.xyz, r9.yyyy, cb3[0].xyzx, r3.xyzx
movc r4.xyz, r9.yyyy, -r8.xyzx, r4.xyzx
movc r6.xyz, r9.xxxx, r1.xyzx, r3.xyzx
movc r7.xyz, r9.xxxx, -r0.xyzx, r4.xyzx
endif 
sincos r0.x, r1.x, r0.w
mul r0.yzw, r7.xxyz, r0.xxxx
mul r1.yzw, r6.xxyz, r1.xxxx
add r0.yzw, r0.yyzw, r1.yyzw
mul r1.xyz, r7.zxyz, r1.xxxx
mul r3.xyz, r6.zxyz, r0.xxxx
add r1.xyz, r1.xyzx, -r3.xyzx
if cb0[0].x
lt r3.xy, l(0,0,0,0), v2.xyxx
lt r3.zw, v2.xxxy, l(0,0,0,0)
iadd r3.xy, -r3.xyxx, r3.zwzz
itof r3.xy, r3.xyxx
utof r0.x, v5.x
utof r1.w, cb0[0].x
div r0.x, r0.x, r1.w
ge r2.w, r0.x, -r0.x
frc r0.x, r0.x
movc r0.x, r2.w, r0.x, -r0.x
mul r0.x, r1.w, r0.x
ftou r0.x, r0.x
mul r1.w, cb3[5].y, cb3[5].x
div r2.w, v2.w, r1.w
ge r3.z, r2.w, -r2.w
frc r2.w, |r2.w|
movc r2.w, r3.z, r2.w, -r2.w
mul r1.w, r1.w, r2.w
ftou r1.w, r1.w
mul r2.w, r3.y, r3.x
lt r2.w, r2.w, l(0)
iadd r3.z, cb0[0].x, l(nan)
iadd r3.z, -r0.x, r3.z
movc r0.x, r2.w, r3.z, r0.x
imad r0.x, r1.w, cb0[0].x, r0.x
ld r3.zw, r0.xxxx, t0.zwxy
lt r3.xy, r3.xyxx, l(0,0,0,0)
add r4.xy, -r3.zwzz, l(1,1,0,0)
movc r3.xy, r3.xyxx, r4.xyxx, r3.zwzz
else 
mov r3.xy, v4.xyxx
endif 
add r3.xy, r3.xyxx, cb3[10].xyxx
mul r3.xy, r3.xyxx, |v2.xyxx|
mul r3.xzw, r0.yyzw, r3.xxxx
add r3.xzw, r2.xxyz, r3.xxzw
mul r4.xyz, r1.yzxy, r3.yyyy
add r3.xyz, r3.xzwx, r4.xyzx
frc o0.w, v2.w
add r4.xyz, cb1[72].xyzx, cb1[73].xyzx
add r2.xyz, r2.xyzx, r4.xyzx
mul r4.xyz, r0.wyzw, r1.zxyz
mad r4.xyz, r0.zwyz, r1.xyzx, -r4.xyzx
dp3 r0.x, r4.xyzx, r4.xyzx
rsq r0.x, r0.x
mul r4.xyz, r0.xxxx, r4.xyzx
lt r5.xy, cb3[8].zzzz, l(0.5,1.5,0,0)
add r6.xyz, r2.xyzx, -cb3[3].xyzx
dp3 r0.x, r6.xyzx, r6.xyzx
rsq r0.x, r0.x
mul r7.xyz, r0.xxxx, r6.xyzx
dp3 r0.x, cb3[4].xyzx, r6.xyzx
mad r6.xyz, r0.xxxx, cb3[4].xyzx, cb3[3].xyzx
add r2.xyz, r2.xyzx, -r6.xyzx
dp3 r0.x, r2.xyzx, r2.xyzx
rsq r0.x, r0.x
mul r2.xyz, r0.xxxx, r2.xyzx
movc r2.xyz, r5.yyyy, r7.xyzx, r2.xyzx
movc r2.xyz, r5.xxxx, r4.xyzx, r2.xyzx
mul r4, r3.xxxx, cb1[0].xyzw
mul r5, r3.yyyy, cb1[1].xyzw
add r4, r4.xyzw, r5.xyzw
mul r5, r3.zzzz, cb1[2].xyzw
add r4, r4.xyzw, r5.xyzw
add o3, r4.xyzw, cb1[3].xyzw
mul r4.xyz, r1.xyzx, r2.yzxy
mad r1.xyz, r1.zxyz, r2.zxyz, -r4.xyzx
dp3 r0.x, r1.xyzx, r0.yzwy
lt r1.x, l(0), r0.x
lt r0.x, r0.x, l(0)
iadd r0.x, -r1.x, r0.x
itof o1.w, r0.x
mov o0.xyz, r0.yzwy
mov o1.xyz, r2.xyzx
mov o2.xyz, r3.xyzx
ret 
