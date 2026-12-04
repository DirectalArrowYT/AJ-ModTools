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
dcl_output o2
dcl_output o3.xyz
dcl_output_siv o4, 1
dcl_temps 13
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
mul r3.xyz, v1.xxxx, cb2[2].xyzx
mul r4.xyz, v1.yyyy, cb2[3].xyzx
add r3.xyz, r3.xyzx, r4.xyzx
mul r4.xyz, v1.zzzz, cb2[4].xyzx
add r3.xyz, r3.xyzx, r4.xyzx
add r1.xyz, r1.xyzx, r3.xyzx
add r0.xyz, r0.xyzx, -cb1[109].xyzx
add r2.xyz, r2.xyzx, cb1[112].xyzx
mul r0.xyz, r0.xyzx, l(2.09715e+06,2.09715e+06,2.09715e+06,0)
add r2.xyz, r2.xyzx, r0.xyzx
add r1.xyz, r1.xyzx, cb1[112].xyzx
add r0.xyz, r0.xyzx, r1.xyzx
mul r0.w, v2.z, cb3[8].x
add r0.w, r0.w, cb3[8].y
add r1.xyz, -cb1[63].xyzx, cb1[65].xyzx
mul r1.xyz, r1.xyzx, cb3[6].wwww
add r1.xyz, r1.xyzx, cb1[63].xyzx
add r3.xyz, -cb1[62].xyzx, cb1[64].xyzx
mul r3.xyz, r3.xyzx, cb3[6].wwww
add r3.xyz, r3.xyzx, cb1[62].xyzx
add r4.xyz, -r1.xyzx, cb3[0].xyzx
mul r4.xyz, r4.xyzx, cb3[0].wwww
add r1.xyz, r1.xyzx, r4.xyzx
add r4.xyz, r3.xyzx, cb3[1].xyzx
mul r4.xyz, r4.xyzx, cb3[1].wwww
add r3.xyz, -r3.xyzx, r4.xyzx
add r4.xyz, -r2.zxyz, cb1[69].zxyz
dp3 r1.w, r4.yzxy, r4.yzxy
max r2.w, r1.w, l(1e-08)
rsq r2.w, r2.w
mul r4.xyz, r2.wwww, r4.xyzx
lt r2.w, l(0), cb3[6].x
if r2.w
mul r1.w, r1.w, cb3[6].y
add_sat r1.w, r1.w, -cb3[6].z
mul r5.xyz, r4.zxyz, l(1,0,0,0)
mul r6.xyz, r4.xyzx, l(0,1,0,0)
add r5.xyz, r5.xyzx, -r6.xyzx
dp3 r2.w, r5.xyzx, r5.xyzx
max r2.w, r2.w, l(1e-08)
rsq r2.w, r2.w
mul r5.xyz, r2.wwww, r5.xyzx
mul r6.xyz, r4.zxyz, r5.zxyz
mul r7.xyz, r4.xyzx, r5.yzxy
add r6.xyz, r6.xyzx, -r7.xyzx
add r5.xyz, -r1.xyzx, r5.xyzx
mul r5.xyz, r1.wwww, r5.xyzx
add r5.xyz, r1.xyzx, r5.xyzx
dp3 r2.w, r5.xyzx, r5.xyzx
rsq r2.w, r2.w
mul r5.xyz, r2.wwww, r5.xyzx
add r6.xyz, -r3.xyzx, r6.xyzx
mul r6.xyz, r1.wwww, r6.xyzx
add r6.xyz, r3.xyzx, r6.xyzx
dp3 r1.w, r6.xyzx, r6.xyzx
rsq r1.w, r1.w
mul r6.xyz, r1.wwww, r6.xyzx
else 
add r7.xyz, -r0.xyzx, r2.xyzx
dp3 r1.w, r7.xyzx, r7.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r7.xyz, r1.wwww, r7.xyzx
mul r8.xyz, r4.zxyz, r7.zxyz
mul r9.xyz, r4.xyzx, r7.yzxy
add r8.xyz, r8.xyzx, -r9.xyzx
dp3 r1.w, r8.xyzx, r8.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r8.xyz, r1.wwww, r8.xyzx
mul r9.xyz, r4.xyzx, cb3[0].yzxy
mul r10.xyz, r4.zxyz, cb3[0].zxyz
add r9.xyz, r9.xyzx, -r10.xyzx
dp3 r1.w, r9.xyzx, r9.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r9.xyz, r1.wwww, r9.xyzx
lt r10.xyz, l(0,0,0,0), cb3[2].yzwy
mul r11.xyz, r4.zxyz, l(1,0,0,0)
mul r12.xyz, r4.xyzx, l(0,1,0,0)
add r11.xyz, r11.xyzx, -r12.xyzx
dp3 r1.w, r11.xyzx, r11.xyzx
max r1.w, r1.w, l(1e-08)
rsq r1.w, r1.w
mul r11.xyz, r1.wwww, r11.xyzx
mul r12.xyz, r4.zxyz, r11.zxyz
mul r4.xyz, r4.xyzx, r11.yzxy
add r4.xyz, -r4.xyzx, r12.xyzx
movc r1.xyz, r10.zzzz, r11.xyzx, r1.xyzx
movc r3.xyz, r10.zzzz, r4.xyzx, r3.xyzx
movc r1.xyz, r10.yyyy, cb3[0].xyzx, r1.xyzx
movc r3.xyz, r10.yyyy, -r9.xyzx, r3.xyzx
movc r5.xyz, r10.xxxx, r8.xyzx, r1.xyzx
movc r6.xyz, r10.xxxx, -r7.xyzx, r3.xyzx
endif 
sincos r1.x, r3.x, r0.w
mul r1.yzw, r6.xxyz, r1.xxxx
mul r3.yzw, r5.xxyz, r3.xxxx
add r1.yzw, r1.yyzw, r3.yyzw
mul r3.xyz, r6.zxyz, r3.xxxx
mul r4.xyz, r5.zxyz, r1.xxxx
add r3.xyz, r3.xyzx, -r4.xyzx
if cb0[0].x
lt r4.xy, l(0,0,0,0), v2.xyxx
lt r4.zw, v2.xxxy, l(0,0,0,0)
iadd r4.xy, -r4.xyxx, r4.zwzz
itof r4.xy, r4.xyxx
utof r0.w, v5.x
utof r1.x, cb0[0].x
div r0.w, r0.w, r1.x
ge r2.w, r0.w, -r0.w
frc r0.w, r0.w
movc r0.w, r2.w, r0.w, -r0.w
mul r0.w, r1.x, r0.w
ftou r0.w, r0.w
mul r1.x, cb3[5].y, cb3[5].x
div r2.w, v2.w, r1.x
ge r3.w, r2.w, -r2.w
frc r2.w, |r2.w|
movc r2.w, r3.w, r2.w, -r2.w
mul r1.x, r1.x, r2.w
ftou r1.x, r1.x
mul r2.w, r4.y, r4.x
lt r2.w, r2.w, l(0)
iadd r3.w, cb0[0].x, l(nan)
iadd r3.w, -r0.w, r3.w
movc r0.w, r2.w, r3.w, r0.w
imad r0.w, r1.x, cb0[0].x, r0.w
ld r4.zw, r0.wwww, t0.zwxy
lt r4.xy, r4.xyxx, l(0,0,0,0)
add r5.xy, -r4.zwzz, l(1,1,0,0)
movc r4.xy, r4.xyxx, r5.xyxx, r4.zwzz
else 
mov r4.xy, v4.xyxx
endif 
add r4.xy, r4.xyxx, cb3[10].xyxx
mul r4.xy, r4.xyxx, |v2.xyxx|
mul r4.xzw, r1.yyzw, r4.xxxx
add r4.xzw, r2.xxyz, r4.xxzw
mul r5.xyz, r3.yzxy, r4.yyyy
add r4.xyz, r4.xzwx, r5.xyzx
frc o0.w, v2.w
add r0.xyz, -r0.xyzx, r2.xyzx
mul r0.xyz, r0.xyzx, cb3[8].wwww
dp3 r0.w, r0.xyzx, r0.xyzx
rsq r1.x, r0.w
mul o2.xyz, r0.xyzx, r1.xxxx
sqrt o2.w, r0.w
add r0.xyz, cb1[72].xyzx, cb1[73].xyzx
add r0.xyz, r0.xyzx, r2.xyzx
mul r2.xyz, r1.wyzw, r3.zxyz
mad r2.xyz, r1.zwyz, r3.xyzx, -r2.xyzx
dp3 r0.w, r2.xyzx, r2.xyzx
rsq r0.w, r0.w
mul r2.xyz, r0.wwww, r2.xyzx
lt r5.xy, cb3[8].zzzz, l(0.5,1.5,0,0)
add r6.xyz, r0.xyzx, -cb3[3].xyzx
dp3 r0.w, r6.xyzx, r6.xyzx
rsq r0.w, r0.w
mul r7.xyz, r0.wwww, r6.xyzx
dp3 r0.w, cb3[4].xyzx, r6.xyzx
mad r6.xyz, r0.wwww, cb3[4].xyzx, cb3[3].xyzx
add r0.xyz, r0.xyzx, -r6.xyzx
dp3 r0.w, r0.xyzx, r0.xyzx
rsq r0.w, r0.w
mul r0.xyz, r0.wwww, r0.xyzx
movc r0.xyz, r5.yyyy, r7.xyzx, r0.xyzx
movc r0.xyz, r5.xxxx, r2.xyzx, r0.xyzx
mul r2, r4.xxxx, cb1[0].xyzw
mul r5, r4.yyyy, cb1[1].xyzw
add r2, r2.xyzw, r5.xyzw
mul r5, r4.zzzz, cb1[2].xyzw
add r2, r2.xyzw, r5.xyzw
add o4, r2.xyzw, cb1[3].xyzw
mul r2.xyz, r0.yzxy, r3.xyzx
mad r2.xyz, r3.zxyz, r0.zxyz, -r2.xyzx
dp3 r0.w, r2.xyzx, r1.yzwy
lt r1.x, l(0), r0.w
lt r0.w, r0.w, l(0)
iadd r0.w, -r1.x, r0.w
itof o1.w, r0.w
mov o0.xyz, r1.yzwy
mov o1.xyz, r0.xyzx
mov o3.xyz, r4.xyzx
ret 
