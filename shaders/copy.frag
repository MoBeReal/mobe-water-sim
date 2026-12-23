// Stretches the finished picture onto the window.
uniform sampler2D image;
uniform vec4 area; // window rectangle, in pixels: x, y, width, height
out vec4 frag;
void main() { frag = vec4(texture(image, (gl_FragCoord.xy - area.xy) / area.zw).rgb, 1); }
