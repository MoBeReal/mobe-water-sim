// Shared by the light pass and the view pass: follows one ray through glass, air and water,
// in the vessel's own axes. The version line, LOOK, STEPS and the shape (see src/shape.rs) are added when the shaders are built.
precision highp float; precision highp sampler3D;
uniform sampler3D water; uniform float vox; uniform mat3 rot; uniform vec3 cube; uniform vec3 glow; uniform float night;
const float THICK=.022, IOR=1.33, ISO=.5, FLOOR=-1.02;
const vec3 SOAK=vec3(2.3,.62,.17), GLASS=vec3(1.15,.5,.55);
float dens(vec3 p){return textureLod(water,p+.5,0.).r-ISO;}
vec3 normal(vec3 p){vec2 e=vec2(vox*1.3,0);return -normalize(vec3(dens(p+e.xyy)-dens(p-e.xyy),dens(p+e.yxy)-dens(p-e.yxy),dens(p+e.yyx)-dens(p-e.yyx))+1e-6);}
uniform bool openTop; // the top is off: rays and water pass freely through the opening
// ---- The glass. gap: distance to the inner wall. enter: how far a ray goes until it is inside the wall grown
// by `grow`, or -1. leave: how far until it is out again. outward: straight out of the nearest wall.
vec2 box(vec3 o,vec3 d,vec3 s){vec3 m=1./(d+vec3(equal(d,vec3(0)))*1e-6),a=-m*o,k=abs(m)*s,u=a-k,v=a+k;float n=max(max(u.x,u.y),u.z),f=min(min(v.x,v.y),v.z);return n>f||f<0.?vec2(-1):vec2(max(n,0.),f);}
#if SHAPE==0
const int PARTS=1;
float gap(vec3 p){vec3 a=abs(p);return max(a.x,max(a.y,a.z))-.5;}
float enter(vec3 o,vec3 d,float grow){vec2 t=box(o,d,vec3(.5+grow));return t.y<0.?-1.:t.x;}
float leave(vec3 o,vec3 d,float grow){return max(box(o,d,vec3(.5+grow)).y,0.);}
vec3 outward(vec3 p){vec3 a=abs(p),s=sign(p);return a.x>a.y&&a.x>a.z?vec3(s.x,0,0):a.y>a.z?vec3(0,s.y,0):vec3(0,0,s.z);}
#elif SHAPE==1
const int PARTS=1;
float gap(vec3 p){return length(p)-RADIUS;}
vec2 ball(vec3 o,vec3 d,float r){float b=dot(o,d),h=b*b-dot(o,o)+r*r;if(h<0.)return vec2(-1);h=sqrt(h);return vec2(-b-h,-b+h);}
float enter(vec3 o,vec3 d,float grow){vec2 t=ball(o,d,RADIUS+grow);return t.y<=0.?-1.:max(t.x,0.);}
float leave(vec3 o,vec3 d,float grow){return max(ball(o,d,RADIUS+grow).y,0.);}
vec3 outward(vec3 p){return normalize(p);}
#else
// Turned vessels: q is the distance from the axis and the height. The same formulas as in src/shape.rs.
float disc(vec2 q,float r,float y,float w){return length(vec2(max(q.x-r,0.),q.y-y))-w;}
float ring(vec2 q,float r,float y,float w){return length(q-vec2(r,y))-w;}
float tube(vec2 q,float r,float a,float b,float w){vec2 v=vec2(q.x-r+w,abs(q.y-(a+b)*.5)-(b-a)*.5+w);return min(max(v.x,v.y),0.)+length(max(v,0.))-w;}
float egg(vec2 q,float w,float e,float y){float r=w-e;q.y-=y;return(q.y<0.?length(q)-r:1.7320508*(q.x+r)<q.y?length(q-vec2(0,1.7320508*r)):length(q+vec2(r,0))-2.*r)-e;}
float cone(vec2 q,float r,float a,float b,float w){
  vec2 v=vec2(r,b-a);q.y=b-q.y;float l=min(length(q-v*clamp(dot(q,v)/dot(v,v),0.,1.)),length(q-vec2(clamp(q.x,0.,r),v.y)));
  return(q.x*v.y<q.y*r&&q.y<v.y?-l:l)-w;
}
float flow(float a,float b,float k){float h=max(k-abs(a-b),0.)/k;return min(a,b)-h*h*k*.25;}
float profile(vec2 q){return PROFILE(q);}
float gap(vec3 p){return profile(vec2(length(p.xz),UP(p)));}
// Distance to the wall grown by `grow`. The inside of an open vessel reaches out through the opening.
float wall(vec3 p,float grow){
  float g=gap(p);
  return openTop&&grow==0.?min(g,max(max(length(p.xz)-MOUTH_R,MOUTH_LOW-p.y),g-THICK+1e-3)):g-grow;
}
float enter(vec3 o,vec3 d,float grow){
  vec2 t=box(o,d,SIZE+grow+.004);if(t.y<0.)return -1.;
  float s=t.x;for(int i=0;i<80;i++){float g=wall(o+d*s,grow);if(g<4e-4)return s;s+=g;if(s>t.y)return -1.;}return -1.;
}
// A ray that starts on the wall barely moves away from it at first, so it has only left once it nears the wall again.
float leave(vec3 o,vec3 d,float grow){
  float s=0.,last=-1.;
  for(int i=0;i<90;i++){float g=-wall(o+d*s,grow);if(g<4e-4&&g<last)break;last=g;s+=max(g,1e-3);}
  return s;
}
vec3 outward(vec3 p){
  float r=length(p.xz);const float e=1e-3;
  float x=gap(vec3(r+e,p.y,0))-gap(vec3(r-e,p.y,0)),y=gap(vec3(r,p.y+e,0))-gap(vec3(r,p.y-e,0));
  return normalize(vec3(p.xz/max(r,1e-5)*x,y).xzy+vec3(0,1e-9,0));
}
#endif
bool mouthAt(vec3 p){return openTop&&MOUTH(p);}
float fres(float c,float f0){return f0+(1.-f0)*pow(clamp(1.-c,0.,1.),5.);}
vec3 room(vec3 o,vec3 d,float lod);
// What a stretch of water does to the light: swallows some, and glows a little.
void soak(float s,inout vec3 through,inout vec3 adds){
  vec3 k=exp(-SOAK*s);
#ifdef LOOK
  // White light makes the water blue; coloured lamps add their own tint.
  vec3 tint=glow-min(glow.r,min(glow.g,glow.b));
  adds+=through*(1.-k)*mix(vec3(.02,.20,.38),vec3(.015,.20,.40),night)*glow*(1.-exp(-s*1.5));
  adds+=through*tint*.2*(1.-exp(-s*1.3));
  adds+=through*night*(1.-exp(-s*1.7))*vec3(.008,.105,.235)*glow; // a lit glow, so the water stays blue in a dark room
#endif
  through*=k;
}
// o,d go in as the ray and come out as the ray leaving the glass; through = light kept; adds = light picked up
void trace(inout vec3 o,inout vec3 d,out vec3 through,out vec3 adds){
 through=vec3(1);adds=vec3(0);
 for(int part=0;part<PARTS;part++){
  float g=enter(o,d,THICK);if(g<0.)return;
#ifdef LOOK
  if(part>0&&!mouthAt(o+d*g)){vec3 e=o+d*g,m=outward(e);float f=fres(max(-dot(m,d),0.),.045);adds+=through*f*room(e,reflect(d,m),1.);through*=1.-f;}
#endif
  o+=d*g;float t=enter(o,d,0.),whole=leave(o,d,THICK);
  bool gate=mouthAt(o);
  if(t<0.||t>whole){if(!gate)through*=exp(-GLASS*whole*2.);o+=d*(whole+2e-3);continue;} // only through the wall
  if(!gate)through*=exp(-GLASS*t);
  vec3 p=o+d*t;bool wet=dens(p+d*vox*.3)>0.,away=false;
  if(wet&&!mouthAt(p))d=refract(d,outward(p),1./IOR);
#if SHAPE
  p-=outward(p)*1.2e-3; // start safely inside, or a grazing ray would leave at once
#endif
  for(int i=0;i<BOUNCES;i++){
    float end=leave(p+d*1e-4,d,0.),s=0.,was=0.;bool hit=false;
    float v=0.;
    for(int j=0;j<STEPS;j++){
      was=s;s+=mix(.009,.032,smoothstep(.06,.42,abs(v)));
      if(j==0)s=.008;
      if(s>=end)break;
      v=dens(p+d*s);
      if((v>0.)!=wet){hit=true;break;}
    }
    if(hit){float a=was,c=s;for(int k=0;k<5;k++){float m=.5*(a+c);if((dens(p+d*m)>0.)==wet)a=m;else c=m;}s=c;}else s=end;
    p+=d*s;
    if(wet)soak(s,through,adds);
    if(hit){
      vec3 m=normal(p);if(dot(m,d)>0.)m=-m;float c=-dot(m,d);
      vec3 r=refract(d,m,wet?IOR:1./IOR);
      if(r==vec3(0)){d=reflect(d,m);p+=d*.003;continue;}
      float f=fres(wet?-dot(m,r):c,.02);
#ifdef LOOK
      if(!wet){vec3 q=reflect(d,m);adds+=through*f*room(p,q,2.);}
#endif
      through*=1.-f;d=r;wet=!wet;p+=d*.003;
    }else{
      if(mouthAt(p)){away=true;break;}
      vec3 m=-outward(p);bool mirrored=false; // a flag, since Android's emulator gets lost after a `continue` here
      if(wet){vec3 r=refract(d,m,IOR);if(r==vec3(0)){d=reflect(d,m);p+=m*1.2e-3;mirrored=true;}else{through*=1.-fres(-dot(m,r),.04);d=r;}}
      else{float f=fres(-dot(m,d),.05);
#ifdef LOOK
        adds+=through*f*room(p,reflect(d,m),2.);
#endif
        through*=1.-f;}
      if(!mirrored){away=true;break;}
    }
  }
  whole=leave(p,d,THICK);if(!mouthAt(p))through*=exp(-GLASS*min(whole,.2));o=p+d*(whole+2e-3);
  if(!away)return;
 }
}

// ---- Water outside the glass, in the room's axes. It lives in its own coarser volume (see src/spill.rs).
uniform sampler3D spill;uniform bool spilling;uniform vec3 spillLow,spillHigh;
float drops(vec3 p){return textureLod(spill,(p-ROOM_LOW)/ROOM_SIZE,0.).r*1.25-.45;}
vec3 dropNormal(vec3 p){vec2 e=vec2(.027,0);return -normalize(vec3(drops(p+e.xyy)-drops(p-e.xyy),drops(p+e.yxy)-drops(p-e.yxy),drops(p+e.yyx)-drops(p-e.yyx))+1e-6);}
// Follows a ray through it until the ray meets the glass, the floor or nothing more.
void outside(inout vec3 o,inout vec3 d,inout vec3 through,inout vec3 adds){
  if(!spilling)return;
  bool wet=false;vec3 c=(spillLow+spillHigh)*.5,h=(spillHigh-spillLow)*.5;
  for(int i=0;i<SPLASHES;i++){
    vec2 t=box(o-c,d,h);if(t.y<0.)return;
    float end=t.y,g=enter((o-cube)*rot,d*rot,THICK);if(g>=0.)end=min(end,g);
    if(d.y<-1e-3)end=min(end,(FLOOR-o.y)/d.y);
    if(t.x>=end)return;
    float s=t.x,was=s,v=drops(o+d*s);bool hit=false;
    if(i==0)wet=v>0.; // straight out of the vessel's opening
    for(int j=0;j<80;j++){
      was=s;s+=mix(.01,.04,smoothstep(.05,.4,abs(v)));if(s>=end)break;
      v=drops(o+d*s);if((v>0.)!=wet){hit=true;break;}
    }
    if(!hit){if(wet)soak(end-t.x,through,adds);o+=d*(end-1e-4);return;}
    float a=was,b=s;for(int k=0;k<5;k++){float m=.5*(a+b);if((drops(o+d*m)>0.)==wet)a=m;else b=m;}
    if(wet)soak(b-t.x,through,adds);
    o+=d*b;vec3 m=dropNormal(o);if(dot(m,d)>0.)m=-m;
    vec3 r=refract(d,m,wet?IOR:1./IOR);
    if(r==vec3(0)){d=reflect(d,m);o+=d*.004;continue;}
    float f=fres(wet?-dot(m,r):-dot(m,d),.02);
#ifdef LOOK
    if(!wet)adds+=through*f*room((o-cube)*rot,reflect(d,m)*rot,2.);
#endif
    through*=1.-f;d=r;wet=!wet;o+=d*.004;
  }
}
