#!/usr/bin/env bash
# Helpers for a human-style check of Homeport from the Galaxy S8 (source this file; screen 720x1480).
# They drive the phone the way a thumb would and let you look at the result:
#   shot NAME            a picture of the phone into $Q        labels / pos / tapon   what is on the screen
#   typ "text", key K    taps on the on-screen keyboard (Gboard), key by key
#   stroke FX FY         one careful slide on the touchpad that can never count as a tap
#   goto X Y [tol] [k]   slides until the PC's pointer is on X,Y (looks after every slide)
#   click, dtap          tap, double tap           gest ...   one finger with exact timing
#   tap2, move2          REAL two-finger touches through the touch screen's own event stream
#                        (two-finger tap = right click; slide = scroll; apart/together = pinch)
#   pcstate              where the PC's pointer is and which window is in front
# Found 2026-11-24: slides shorter than about 32 px count as taps (clicks); monkey's PinchZoom never
# lifts the last finger, so two fingers go through sendevent instead.
A=$HOME/Android/platform-tools/adb; S=988e97324833353158; Q=${Q:-$HOME/.cache/homeport/qa}; mkdir -p "$Q"
HP="env XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland flatpak run --command=homeport io.github.ravenor907.Homeport"
TS=$($A -s $S shell 'getevent -pl 2>/dev/null' | grep -B1 'name:     "sec_touchscreen"' | grep -oE '/dev/input/event[0-9]+')
sh_ () 
{ 
    $A -s $S shell "$@"
}
shot () 
{ 
    $A -s $S exec-out screencap -p > "$Q/$1.png"
}
ui () 
{ 
    $A -s $S exec-out uiautomator dump /dev/tty 2> /dev/null | grep -oE '<node [^>]*>'
}
pos () 
{ 
    ui | grep -E "(text|content-desc)=\"$1\"" | head -1 | grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | tr -c '0-9' ' ' | awk '{print int(($1+$3)/2), int(($2+$4)/2)}'
}
tapon () 
{ 
    local p;
    p=$(pos "$1");
    [ -n "$p" ] || { 
        echo "not on screen: $1";
        return 1
    };
    sh_ input tap $p
}
labels () 
{ 
    ui | grep -oE '(text|content-desc)="[^"]+"' | sort -u | tr '\n' ' ';
    echo
}
key () 
{ 
    local k=$1 x y;
    case $k in 
        q)
            x=41;
            y=1088
        ;;
        w)
            x=112;
            y=1088
        ;;
        e)
            x=183;
            y=1088
        ;;
        r)
            x=252;
            y=1088
        ;;
        t)
            x=324;
            y=1088
        ;;
        y)
            x=396;
            y=1088
        ;;
        u)
            x=467;
            y=1088
        ;;
        i)
            x=538;
            y=1088
        ;;
        o)
            x=609;
            y=1088
        ;;
        p)
            x=680;
            y=1088
        ;;
        a)
            x=77;
            y=1183
        ;;
        s)
            x=147;
            y=1183
        ;;
        d)
            x=218;
            y=1183
        ;;
        f)
            x=288;
            y=1183
        ;;
        g)
            x=359;
            y=1183
        ;;
        h)
            x=430;
            y=1183
        ;;
        j)
            x=501;
            y=1183
        ;;
        k)
            x=572;
            y=1183
        ;;
        l)
            x=643;
            y=1183
        ;;
        z)
            x=147;
            y=1278
        ;;
        x)
            x=218;
            y=1278
        ;;
        c)
            x=288;
            y=1278
        ;;
        v)
            x=359;
            y=1278
        ;;
        b)
            x=430;
            y=1278
        ;;
        n)
            x=501;
            y=1278
        ;;
        m)
            x=572;
            y=1278
        ;;
        shift)
            x=57;
            y=1278
        ;;
        back)
            x=660;
            y=1278
        ;;
        space)
            x=359;
            y=1382
        ;;
        .)
            x=572;
            y=1382
        ;;
        ,)
            x=147;
            y=1382
        ;;
        enter)
            x=660;
            y=1382
        ;;
        [0-9])
            x=$(( 41 + 71 * ( (k + 9) % 10 ) ));
            y=995
        ;;
        *)
            echo "no key $k";
            return 1
        ;;
    esac;
    sh_ input tap $x $y
}
typ () 
{ 
    local s=$1 i c;
    for ((i=0; i<${#s}; i++))
    do
        c=${s:$i:1};
        [ "$c" = " " ] && c=space;
        key "$c";
    done
}
gest () 
{ 
    { 
        printf 'type= raw events\ncount= 10\nspeed= 1.0\nstart data >>\n';
        local a;
        for a in "$@";
        do
            set -- $a;
            case $1 in 
                D)
                    echo "DispatchPointer(0,0,0,$2,$3,1,1,0,1,1,0,0)"
                ;;
                M)
                    echo "DispatchPointer(0,0,2,$2,$3,1,1,0,1,1,0,0)"
                ;;
                U)
                    echo "DispatchPointer(0,0,1,$2,$3,1,1,0,1,1,0,0)"
                ;;
                W)
                    echo "UserWait($2)"
                ;;
            esac;
        done
    } > $Q/g.txt;
    $A -s $S push $Q/g.txt /sdcard/hp-g.txt > /dev/null 2>&1;
    sh_ monkey -f /sdcard/hp-g.txt 1 > /dev/null 2>&1;
    sh_ rm -f /sdcard/hp-g.txt
}
dtap () 
{ 
    gest "D ${1:-360} ${2:-1130}" "W 40" "U ${1:-360} ${2:-1130}" "W 90" "D ${1:-360} ${2:-1130}" "W 40" "U ${1:-360} ${2:-1130}"
}
fslide () 
{ 
    local fx=$1 fy=$2 oy=${3:-1130} ox=360 n i args=();
    n=$(awk -v a=$fx -v b=$fy 'BEGIN{ d=sqrt(a*a+b*b); n=int(d/3); if (n<1) n=1; print n }');
    args+=("D $ox $oy");
    for i in $(seq 1 $n);
    do
        args+=("W 10" "M $((ox + fx*i/n)) $((oy + fy*i/n))");
    done;
    args+=("W 30" "U $((ox+fx)) $((oy+fy))");
    gest "${args[@]}"
}
stroke () 
{ 
    local fx=$1 fy=$2 ox=360 oy=1130 ux uy n i args=() bx by ex ey;
    read ux uy <<< "$(awk -v a=$fx -v b=$fy 'BEGIN{ d=sqrt(a*a+b*b); if (d<0.5) { print "1 0" } else printf "%.4f %.4f", a/d, b/d }')";
    bx=$(awk -v u=$ux 'BEGIN{printf "%d", -45*u}');
    by=$(awk -v u=$uy 'BEGIN{printf "%d", -45*u}');
    ex=$(awk -v u=$ux -v f=$fx 'BEGIN{printf "%d", -45*u + 13*u + f}');
    ey=$(awk -v u=$uy -v f=$fy 'BEGIN{printf "%d", -45*u + 13*u + f}');
    args+=("D $ox $oy");
    for i in $(seq 1 15);
    do
        args+=("W 10" "M $((ox + bx*i/15)) $((oy + by*i/15))");
    done;
    n=$(awk -v a=$((ex-bx)) -v b=$((ey-by)) 'BEGIN{ d=sqrt(a*a+b*b); n=int(d/3); if (n<1) n=1; print n }');
    for i in $(seq 1 $n);
    do
        args+=("W 10" "M $((ox + bx + (ex-bx)*i/n)) $((oy + by + (ey-by)*i/n))");
    done;
    args+=("W 40" "U $((ox+ex)) $((oy+ey))");
    gest "${args[@]}"
}
goto () 
{ 
    local tx=$1 ty=$2 tol=${3:-4} k=${4:-1.92} i c x y dx dy fx fy n=0 px py pf;
    for i in $(seq 1 8);
    do
        c=$(kwin 'print("hpq:" + workspace.cursorPos.x + " " + workspace.cursorPos.y);');
        x=${c% *};
        y=${c#* };
        [ -n "$pf" ] && k=$(awk -v a=$x -v b=$y -v c=$px -v e=$py -v f=$pf -v k=$k 'BEGIN{ m=sqrt((a-c)^2+(b-e)^2); if (f>20 && m>3) { n=m/f; if (n<0.2) n=0.2; if (n>3) n=3; print n } else print k }');
        dx=$((tx-x));
        dy=$((ty-y));
        [ ${dx#-} -le $tol ] && [ ${dy#-} -le $tol ] && { 
            echo "pointer at $x,$y after $n strokes (k=$k)";
            return 0
        };
        read fx fy pf <<< "$(awk -v dx=$dx -v dy=$dy -v k=$k 'BEGIN{ d=sqrt(dx*dx+dy*dy); f=d/k; if (f>230) f=230; printf "%d %d %d", dx/d*f, dy/d*f, f }')";
        px=$x;
        py=$y;
        stroke $fx $fy;
        n=$((n+1));
        sleep 0.2;
    done;
    echo "pointer did not settle: at $x,$y, wanted $tx,$ty (k=$k)";
    return 1
}
click () 
{ 
    sh_ input tap 360 1130
}
kb_close () 
{ 
    tapon "Close" > /dev/null 2>&1;
    sleep 0.8
}
rx () 
{ 
    echo $(( $1 * 4095 / 720 ))
}
ry () 
{ 
    echo $(( $1 * 4095 / 1480 ))
}
tap2 () 
{ 
    sh_ "sendevent $TS 3 47 0; sendevent $TS 3 57 700; sendevent $TS 3 53 $(rx $1); sendevent $TS 3 54 $(ry $2); sendevent $TS 3 48 5; sendevent $TS 3 47 1; sendevent $TS 3 57 701; sendevent $TS 3 53 $(rx $3); sendevent $TS 3 54 $(ry $4); sendevent $TS 3 48 5; sendevent $TS 1 330 1; sendevent $TS 0 0 0; sleep 0.06; sendevent $TS 3 47 0; sendevent $TS 3 57 4294967295; sendevent $TS 3 47 1; sendevent $TS 3 57 4294967295; sendevent $TS 1 330 0; sendevent $TS 0 0 0"
}
move2 () 
{ 
    local x1=$1 y1=$2 x2=$3 y2=$4 dx=$5 dy=$6 n=$7 ex=${8:-$5} ey=${9:-$6} i c;
    c="sendevent $TS 3 47 0; sendevent $TS 3 57 710; sendevent $TS 3 53 $(rx $x1); sendevent $TS 3 54 $(ry $y1); sendevent $TS 3 48 5; sendevent $TS 3 47 1; sendevent $TS 3 57 711; sendevent $TS 3 53 $(rx $x2); sendevent $TS 3 54 $(ry $y2); sendevent $TS 3 48 5; sendevent $TS 1 330 1; sendevent $TS 0 0 0; sleep 0.05";
    for i in $(seq 1 $n);
    do
        c="$c; sendevent $TS 3 47 0; sendevent $TS 3 53 $(rx $((x1+dx*i/n))); sendevent $TS 3 54 $(ry $((y1+dy*i/n))); sendevent $TS 3 47 1; sendevent $TS 3 53 $(rx $((x2+ex*i/n))); sendevent $TS 3 54 $(ry $((y2+ey*i/n))); sendevent $TS 0 0 0";
    done;
    c="$c; sleep 0.05; sendevent $TS 3 47 0; sendevent $TS 3 57 4294967295; sendevent $TS 3 47 1; sendevent $TS 3 57 4294967295; sendevent $TS 1 330 0; sendevent $TS 0 0 0";
    sh_ "$c"
}
kwin () 
{ 
    local tag="hpq$RANDOM$RANDOM" js=$Q/k-$RANDOM.js id t0;
    echo "${1//hpq:/$tag:}" > $js;
    t0=$(date '+%Y-%m-%d %H:%M:%S');
    id=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$js" "$tag" 2> /dev/null);
    qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run > /dev/null 2>&1;
    sleep 0.6;
    qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.stop > /dev/null 2>&1;
    qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$tag" > /dev/null 2>&1;
    rm -f $js;
    journalctl --user --since "$t0" --no-pager -o cat 2> /dev/null | grep -m1 -oE "$tag:.*" | cut -d: -f2-
}
pcstate () 
{ 
    kwin 'var a=workspace.activeWindow; print("hpq:" + workspace.cursorPos.x + "," + workspace.cursorPos.y + " front=" + (a ? a.resourceClass + " [" + a.caption + "]" : "nothing"));'
}
clip () 
{ 
    qdbus6 org.kde.klipper /klipper org.kde.klipper.klipper.getClipboardContents 2> /dev/null | head -3
}
