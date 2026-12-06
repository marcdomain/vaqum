# caption: <b>Fields</b>: columns and totals from text and CSV, like awk made simple

Type "vaqum fields 'sum(amount), count() by region' sales.csv"
Sleep 300ms
Enter
Sleep 3000ms
Type "vaqum fields name,amount sales.csv --where 'amount > 1000' --to table"
Sleep 300ms
Enter
Sleep 3000ms
