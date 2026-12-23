precision highp float;in vec2 was,now;in vec3 tint;out vec4 c;
float area(vec2 p){vec2 x=dFdx(p),y=dFdy(p);return abs(x.x*y.y-x.y*y.x);}
void main(){c=vec4(tint*min(area(was)/max(area(now),1e-9),5.),1);}
