# Test streams for the viewer's decoder

Made the way the PC side makes its stream (`crates/host/src/video.rs`: nv12, no
colour tags, no B pictures, parameter sets before full pictures, a delimiter in
front of every picture). Remake them in the `homeport-build` box, from this
folder, on this PC (the HEVC ones use the AMD card, as the PC side does).

- `steps.*`: 8 grey pictures, each lighter than the one before, so a test can
  tell which picture came out (picture N has luma 40 + 25 N).
- `blue.*`: 3 pictures of the one colour 0x3366cc.
- `screen.*`: 3 pictures of the colour 0x3366cc at a real screen size,
  1920x1080 (not a multiple of 16: coded 1920x1088 and cropped), made with the
  processor compressor's setting as it ships now (slices, several per picture).

```sh
STEPS="nullsrc=s=640x384:r=30,format=yuv420p,geq=lum='40+25*N':cb=128:cr=128"
BLUE="color=c=0x3366cc:s=640x384:r=30"
X264="-c:v libx264 -preset ultrafast -tune zerolatency -x264-params sliced-threads=0:threads=4:bframes=0"
HEVC="-c:v hevc_vaapi -bf 0 -async_depth 1 -rc_mode VBR"
RATE="-b:v 2000k -maxrate 2000k -bufsize 1000k -g 600 -fps_mode passthrough"
for s in "steps 8 $STEPS" "blue 3 $BLUE"; do
  set -- $s
  ffmpeg -y -loglevel error -f lavfi -i "$3" -frames:v $2 -vf format=nv12 $X264 $RATE \
    -bsf:v dump_extra=freq=keyframe,h264_metadata=aud=insert -f h264 $1.h264
  LIBVA_DRIVER_NAME=radeonsi ffmpeg -y -loglevel error -vaapi_device /dev/dri/renderD129 \
    -f lavfi -i "$3" -frames:v $2 -vf format=nv12,hwupload $HEVC $RATE \
    -bsf:v dump_extra=freq=keyframe,hevc_metadata=aud=insert -f hevc $1.hevc
done
```

For `screen.*`:

```sh
SCREEN="color=c=0x3366cc:s=1920x1080:r=30"
SLICED="-c:v libx264 -preset ultrafast -tune zerolatency -x264-params sliced-threads=1:threads=4:bframes=0"
HEVC="-c:v hevc_vaapi -bf 0 -async_depth 1 -rc_mode VBR"
RATE="-b:v 2000k -maxrate 2000k -bufsize 1000k -g 600 -fps_mode passthrough"
ffmpeg -y -loglevel error -f lavfi -i "$SCREEN" -frames:v 3 -vf format=nv12 $SLICED $RATE \
  -bsf:v dump_extra=freq=keyframe,h264_metadata=aud=insert -f h264 screen.h264
LIBVA_DRIVER_NAME=radeonsi ffmpeg -y -loglevel error -vaapi_device /dev/dri/renderD129 \
  -f lavfi -i "$SCREEN" -frames:v 3 -vf format=nv12,hwupload $HEVC $RATE \
  -bsf:v dump_extra=freq=keyframe,hevc_metadata=aud=insert -f hevc screen.hevc
```

