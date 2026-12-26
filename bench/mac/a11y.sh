#!/bin/bash
# Reads and drives examples/access on a Mac the way VoiceOver does, from inside the app. On the Mac itself, after building the example.
cd "$(dirname "$0")/../.."; T=$(mktemp -d); trap 'rm -r $T' EXIT
cat >$T/do <<E
wait 600
ax
wait 400
ax
axpress Wireless
axset 70 Brightness
wait 200
axup Brightness
axselect 7 4 Device name
wait 200
ax
axset Kitchen Device name
wait 200
ax
axpress People
wait 300
axpress Mika Tanaka 1
wait 200
axpress Remove all
wait 300
ax
axpress Remove
wait 300
ax
quit
E
bash bench/mac/run.sh access $T/do 20 >$T/log 2>&1
[ -n "$V" ] && cat $T/log
fail=0; is() { if grep -qE "$2" $T/log; then echo "ok      $1"; else echo "FAILED  $1"; fail=1; fi; }
is "window" 'AXGroup|AXWindow'
is "switch by name" '"Wireless" = 1'
is "slider named by its caption" 'AXSlider "Brightness" = 40'
is "disabled button" 'AXButton "Nothing".* disabled'
is "a press turns the switch off" '"Wireless" = 0'
is "slider set and stepped" 'AXSlider "Brightness" = 75'
is "text, selection and characters" 'text "Living room" selected \{7, 4\}, second character [0-9]+,[0-9]+ [3-9]x[12][0-9]'
is "text set from outside" 'text "Kitchen"'
is "changes are told" 'ax: AXValueChanged'
is "list" 'AX(List|Table|Outline) "People"'
is "message read out" 'AXAnnouncementRequested .*Opened Mika Tanaka'
is "dialog" '"Remove everybody\?"'
is "status read out" 'AXAnnouncementRequested .*Nobody here'
is "ended by itself" 'exit 0'
exit $fail
