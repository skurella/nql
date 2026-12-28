import json, itertools, random
rnd = random.Random(5)
out = set()
U='university'
inputs = ['students','results','courses','courses.lectures','flatten(courses.lectures)','it','lectures','staff','students[cohort > 1]','results.{*, pass: grade > 50}','[{a: 1, b: "x"}, {a: 2, b: "y"}]','degrees','years','flatten(degrees.years.modules)','term','department','value','x','students.name']
bys = ['', ', by: {cohort}', ', by: {*}', ', by: {x => *}', ', by: {x => x.cohort}', ', by: {cohort: it.cohort}', ', by: {k: cohort, cohort}', ', by: {cohort: cohort + 1}', ', by: {c: cohort, cohort: c}', ', by: {grade, course_title}', ', by: {week}', ', by: {w: week, t: count(it)}', ', by: {value: 1}', ', by: {x => value: x}', ', by: {name: department}', ', by: {d: department, n: term.weeks}', ', by: {a}', ', by: {b, a}', ', by: {k: grade > 50}', ', by: cohort', ', by: {it => cohort}', ', by: {}', ', by: {title, staff_name}', ', by: {n: count(lectures)}', ', by: {student_name: student_name, g: grade // 10}', ', by: {x => g: x.grade, grade}', ', by: {k: {cohort}}', ', by: {k: [cohort]}', ', by: {y: year}', ', by: {name: it.name}', ', by: {name: x.name}', ', by: {x => name: x.name}', ', by: {g => name: g.name, cohort: g.cohort}']
intos = ['', ', into: {n: count(it)}', ', into: {*}', ', into: {x => *, n: count(x)}', ', into: {x => n: count(x), m: count(it)}', ', into: {n: count(value)}', ', into: {names: name}', ', into: {g: sum(grade), c: cohort}', ', into: {cohort: 1}', ', into: {v: it, w: it.name}', ', into: {inner: group(it, by: {name})}', ', into: {inner: group(it, by: {name}, into: {n: count(it)})}', ', into: {x => inner: group(x, by: {y => g: y.grade}, into: {z => n: count(z), o: count(x)})}', ', into: {n: count(it), d: department}', ', into: {top: max(grade), who: it[grade > 80].student_name}', ', into: {f: it.{*}}', ', into: {f: it.{y => *, q: 1}}', ', into: 1', ', into: {value: it}', ', into: {k: k}', ', into: {s: students}', ', into: {l: [count(it), 1]}', ', into: {a: sum(a), b: single(b)}', ', into: {n: count(it), n2: n + 1}', ', into: {it => n: 1}', ', into: {p: it | count(it)}', ', into: {p: it | q => count(q)}']
wraps = ['%s', 'courses.{t: title, g: %s}', 'courses.(%s)', 'courses.(c => %s)', 'students | %s', 'results | r => %s', 'count(%s)', '(%s).{*}', '(%s)[true]', '(%s).(it)', 'degrees.{name, y: years.{year, g: %s}}', '{a: %s}', '[%s]', '(%s).value', '(%s).value.name', 'degrees.years.(%s)', 'courses.{x => g: %s}', '(%s) | {*}', 'courses[count(%s) > 0]','flatten((%s).value)']
for _ in range(60000):
    q = rnd.choice(wraps) % ('group(%s%s%s)' % (rnd.choice(inputs), rnd.choice(bys), rnd.choice(intos)))
    if rnd.random() < 0.15:
        q = rnd.choice(wraps) % q
    out.add((U, q))
O='optional'
oin = ['rows','marks','xs','ys','zs','grid','opt_rows','nested','deep','people','transcripts','people.scores','people.address','mark','r','s','s.marks','customer','transcript.marks','flag','price','five','people.age','people.name','s_null','empty_zs','customer.address','customer.address.city']
ops = ['%s','%s!','%s ?? 0','%s ?? %s','has_value(%s)','%s.f','%s.{*}','%s[true]','%s[it > 1]','%s[has_value(it)]','count(%s)','sum(%s)','flatten(%s)','group(%s)','group(%s, by: {k})','%s.(it!)','%s.(it ?? 0)','%s!.(it)','%s | it!','%s | x => has_value(x)','single(%s)','[%s, %s]','%s + 1','%s + %s','-%s','not %s','%s and %s','%s.(x => x ?? 1)','%s[x => has_value(x)]','max(%s)','avg(%s)','%s = %s','{a: %s, b: a!}','people.{name, v: %s}','people.(%s)','people[%s]','xs.(%s)','ys!.(%s)','%s.{c: it}','%s!!','(%s ?? %s) ?? 0','%s.g','%s.marks','%s.city','%s.address','%s!.address!.city', '%s.scores', '%s.age ?? 0', 'people[has_value(%s)]', 'people.{*, z: %s}', 'group(people, by: {a: %s})','group(people, by: {name}, into: {z: %s})']
def fill(t, depth):
    n = t.count('%s')
    args = tuple((rnd.choice(oin) if depth == 0 or rnd.random() < 0.4 else '(' + fill(rnd.choice(ops), depth-1) + ')') for _ in range(n))
    return t % args
for _ in range(60000):
    out.add((O, fill(rnd.choice(ops), rnd.choice([0,1,1,2]))))
C='casts'
cin = ['rows','rows.mark','rows.weight','rows.bonus','zs','zn','ys','xss','posts','posts.tags','visits','visits.a','1','1.5','"a"','true','mark','weight','bonus','name','code','visits.id','rows.name']
cops = ['%s + %s','%s / %s','%s = %s','%s < %s','%s ?? %s','sum(%s)','avg(%s)','min(%s)','max(%s)','rows.(%s)','rows[%s]','[%s, %s]','-%s','%s!','rows.{a: %s, b: a + 1.5}','count(%s)','has_value(%s)','single(%s)','flatten(%s)','%s // %s','%s % %s','rows.{x: %s} | sum(x)','group(rows, by: {k: %s})','group(rows, by: {name}, into: {s: %s})','%s.(it + 0.5)','%s[it > 0.5]','xss.(%s)','visits.(%s)','%s.a!.b!.c','%s.b','%s and %s','{a: %s}.a + 1.0','%s * %s', 'any(%s)', 'all(%s)','posts.(%s)','posts.tags.(%s)','%s.(x => x + mark)','%s | y => y + %s']
def fillc(t, depth):
    n = t.count('%s')
    args = tuple((rnd.choice(cin) if depth == 0 or rnd.random() < 0.4 else '(' + fillc(rnd.choice(cops), depth-1) + ')') for _ in range(n))
    t2 = t.replace('% %s', '%% %s') if '% %s' in t else t
    return t2 % args
for _ in range(60000):
    out.add((C, fillc(rnd.choice(cops), rnd.choice([0,1,1,2]))))
for it in sorted(out): print(json.dumps(it))
