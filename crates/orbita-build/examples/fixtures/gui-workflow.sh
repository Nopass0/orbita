if test -f a.txt; then
    for word in alpha beta; do
        echo "$word" | grep beta >> loop.txt
    done
    cat a.txt > copy.txt
    pwd > proof.txt
else
    exit 1
fi
