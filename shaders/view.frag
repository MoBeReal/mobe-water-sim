// One layer of `caustic` per lamp holds the light it sends through the cube onto its patch of floor.
uniform sampler2DArray caustic;uniform int lamps;uniform vec4 patches[LAMPS];uniform vec3 lampAt[LAMPS],lampPower[LAMPS];uniform float ambient;
uniform vec3 eye;uniform vec2 mid;uniform float zoom;uniform mat3 cam;out vec4 frag;
float lines(vec2 p,float w){vec2 g=abs(fract(p*2.5)-.5)/2.5;float k=.5/2.5-max(g.x,g.y);return 1.-smoothstep(.0025,.0025+w,k);}
// The lamps themselves: a bright ball with a halo, larger in reflections. Only what is nearer than `end`.
vec3 bulbs(vec3 o,vec3 d,float end,float lod){
  vec3 c=vec3(0);
  for(int i=0;i<lamps;i++){
    vec3 v=lampAt[i]-o;float t=dot(v,d);if(t<0.||t>end)continue;
    float q=length(v-d*t),r=.06+.05*lod,b=max(lampPower[i].r,max(lampPower[i].g,lampPower[i].b));if(b<=0.)continue;
    c+=(lampPower[i]+.35*b)*1.3*smoothstep(r,r*.75,q)+lampPower[i]*.0016/(q*q+.004);
  }
  return c;
}
vec3 room(vec3 o,vec3 d,float lod){ // o,d in cube axes
  o=rot*o+cube;d=rot*d;
  vec3 far=mix(vec3(.80,.795,.77),vec3(.047,.082,.112),night)*ambient;
  if(d.y<-1e-3){
    float t=(FLOOR-o.y)/d.y;vec2 p=(o+d*t).xz;float r=length(p-vec2(0,-.2));
    vec3 base=mix(vec3(.86,.855,.83),vec3(.25,.325,.385),night);
    base*=1.-lines(p,.004+.003*lod+t*.0012)*mix(.13,.4,night);
    float fill=mix(.56,.34,night);
    vec3 light=vec3(fill*ambient);
    for(int i=0;i<lamps;i++){
      vec3 v=lampAt[i]-vec3(p.x,FLOOR,p.y);float away=length(v);vec3 L=vec3(1);
      vec2 u=(p-patches[i].xy)/patches[i].zw;float edge=max(abs(u.x),abs(u.y));
      if(edge<1.){
        L=textureLod(caustic,vec3(u*.5+.5,i),1.2+lod*.5).rgb*.6+textureLod(caustic,vec3(u*.5+.5,i),3.2).rgb*.4;
        L=mix(L,vec3(1),smoothstep(.85,1.,edge));}
      light+=lampPower[i]*L*mix(.46,1.,night)*v.y/away*pow(5.4/away,1.4);
    }
    vec3 c=base*light;
    c=mix(c,far,smoothstep(1.2,mix(7.,5.,night),r));
    return c+bulbs(o,d,t,lod);
  }
  vec3 c=mix(far,mix(vec3(.93,.94,.95),vec3(.075,.12,.165),night)*ambient,smoothstep(0.,.7,d.y));
  // softboxes, seen only as reflections
  vec2 a=d.xz/max(d.y,.05)-vec2(-.55,.35);c+=ambient*mix(1.5,1.9,night)*smoothstep(.06,0.,max(abs(a.x)-.5,abs(a.y)-.34));
  vec2 b=vec2(atan(d.x,d.z)-.95,d.y-.42);c+=ambient*mix(.7,1.,night)*smoothstep(.04,0.,max(abs(b.x)-.16,abs(b.y)-.3));
  return c+bulbs(o,d,1e4,lod);
}
void main(){
  vec3 D=normalize(cam*vec3((gl_FragCoord.xy-mid)*zoom,-1)),O=eye,first=D,c,far=vec3(1),near=vec3(0);
  outside(O,D,far,near);
  vec3 d=D*rot,o=(O-cube)*rot;
  float g=enter(o,d,THICK);
  if(g<0.)c=room(o,d,0.);
  else{
    vec3 e=o+d*g,m=outward(e),q=abs(e),refl=vec3(0),th,ad;float f=0.;
    if(!mouthAt(e)){
#if SHAPE==0
      vec3 bev=sign(e)*smoothstep(.502,.522,q);m=normalize(m+bev*.9*(1.-abs(m))); // rounded edges catch the light
      float rim=dot(abs(bev),1.-abs(outward(e)));
#else
      float rim=pow(1.-max(-dot(m,d),0.),3.);
      if(openTop&&e.y>0.)rim+=smoothstep(.028,.004,length(e.xz)-MOUTH_R)*step(MOUTH_R,length(e.xz)); // the cut edge
#endif
      f=fres(max(-dot(m,d),0.),.045);
      refl=room(e,reflect(d,m),1.)*f+mix(vec3(.13),vec3(.10,.15,.18),night)*(.25+.75*min(glow,vec3(1.6)))*rim;
    }
    trace(o,d,th,ad);
    vec3 O2=rot*o+cube,D2=rot*d;outside(O2,D2,th,ad);
    c=refl+(1.-f)*(ad+th*room((O2-cube)*rot,D2*rot,0.))+bulbs(O,D,g,0.);
  }
  c=near+far*c;
  if(O!=eye)c+=bulbs(eye,first,length(O-eye),0.);
  c=mix(c,1.-.22*exp(-(c-.78)/.22),step(.78,c));
  c+=(fract(sin(dot(gl_FragCoord.xy,vec2(12.9898,78.233)))*43758.5453)-.5)/255.;
  frag=vec4(c,1);
}
