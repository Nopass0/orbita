pkg install stdin-rs
echo $? > /home/stdin-capacity-install
run stdin-rs oversize-probe < /home/stdin-over.bin > /home/stdin-over-error
echo $? > /home/stdin-over-exit
run stdin-rs capacity < /home/stdin-capacity.bin
echo $? > /home/stdin-capacity-exit
run stdin-rs quoted < "/home/вход с пробелом.bin"
echo $? > /home/stdin-quoted-exit
