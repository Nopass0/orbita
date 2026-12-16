run hello < /home/input < /home/empty > /home/order-good.out
echo $? > /home/order-good
run hello < /home/input < /home/no-input > /home/order-missing.out
echo $? > /home/order-missing
run hello < /home/input < /home > /home/order-dir.out
echo $? > /home/order-dir
run hello < /home/no-input < /home/input > /home/order-reverse.out
echo $? > /home/order-reverse
