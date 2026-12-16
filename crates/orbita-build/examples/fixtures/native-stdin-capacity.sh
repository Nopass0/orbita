pkg install stdin-rs
echo $? > /home/stdin-capacity-install
run stdin-rs oversize-probe < /home/stdin-over.bin > /home/stdin-over-error
echo $? > /home/stdin-over-exit
run stdin-rs capacity < /home/stdin-capacity.bin
echo $? > /home/stdin-capacity-exit
run stdin-rs quoted < "/home/вход с пробелом.bin"
echo $? > /home/stdin-quoted-exit
cd "/home/папка ввода"
run stdin-rs relative < "вход с пробелом.bin" > "вывод с пробелом.txt"
echo $? > stdin-relative-exit
pwd > stdin-relative-cwd
