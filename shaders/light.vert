
// Light grid: each vertex is one beam from the lamp, sent through the glass; where beams bunch up the floor is bright.
in vec2 a;uniform vec4 patch_;uniform vec3 lamp;out vec2 was,now;out vec3 tint;
void main(){
  vec2 f=patch_.xy+a*patch_.zw*1.06;
  vec3 O=lamp,D=normalize(vec3(f.x,FLOOR,f.y)-lamp),th=vec3(1),ad=vec3(0),t2,a2;vec2 to=f;bool bent=spilling;
  outside(O,D,th,ad);
  vec3 o=(O-cube)*rot,d=D*rot;
  if(enter(o,d,THICK)>=0.){trace(o,d,t2,a2);th*=t2;O=rot*o+cube;D=rot*d;bent=true;outside(O,D,th,ad);}
  if(bent){if(D.y<-.12)to=(O+D*(FLOOR-O.y)/D.y).xz;else th=vec3(0);}
  was=f;now=to;tint=th;gl_Position=vec4((to-patch_.xy)/patch_.zw,0,1);
}
