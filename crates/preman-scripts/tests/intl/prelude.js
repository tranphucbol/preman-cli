const N = (o, n) => new Intl.NumberFormat("en-US", o).format(n);
const D = (o, t) => new Intl.DateTimeFormat("en-US", o).format(t);
const DR = (o) => new Intl.DateTimeFormat("en-US", o).resolvedOptions();
const sortBy = (list, o) => [...list].sort(new Intl.Collator("en-US", o).compare);
const row = (list, i, o) => { const c = new Intl.Collator("en-US", o); return list.map((b) => Math.sign(c.compare(list[i], b))).join(""); };
const WORDS = ["a","A","á","à","â","ä","å","ã","ā","ă","ą","æ","Æ","ae","AE","b","B","c","ç","C","Ç","d","ð","đ","e","é","è","ê","ë","E","É","f","g","h","i","ı","I","İ","í","î","ï","l","ł","n","ñ","Ñ","o","ø","ö","œ","oe","s","ß","ss","SS","ſ","t","þ","u","ü","z","Z","ž"," ","_","-",",",".","!","?","'","\"","(","@","*","/","&","#","%","+","<","=","$","€","0","1","2","9","10","01","½","ﬁ","fi","a b","ab","a-b","a_b","Ab","aB","résumé","resume","Resume","rèsume","coop","co-op","co op","Co-op","file10","file2","file02","File1","α","β","Ω","ω","я","Я","ж","中","日","😀","","x́","é","é","item 10","item 9","Ö","Ø","Å","Zürich","zurich","Straße","strasse"];
