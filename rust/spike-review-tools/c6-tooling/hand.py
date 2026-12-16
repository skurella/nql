import json
qs = r'''
"it's"
"say \"hi\""
"both ' and \""
"café ☕ 😀"
"tab\there"
"new\nline"
"\u0007"
"\x7f"
"\x00"
"\\"
"\'"
"é x"
" "
"😀"
"\U0001F600"
""
{}
[]
[[]]
[{}]
{a: {}}
{a: []}
{a: [[]], b: [{}]}
[[], [1]]
[{}, {}]
students[cohort > 9999]
students[cohort > 9999].{}
students.{}
students[cohort > 9999].name
courses.lectures[week > 99]
courses.{l: lectures[week > 99]}
group(students[cohort > 9999], by: {cohort})
{é: 1}
{é: 1}.é
{x: "é😀"}.x
"😀" = students.name
students.{n: "😀", c: cohort}.c
{"a b": 1}
{it's: 1}
{a: "it's", b: "q\"q", c: "é"}
[["it's"], ["\"", "'"]]
students.{name, q: "'\"'"}
-0.0
0.0
- 0.0
0.0 * -1
0.0 * -1.0
1e16
1e15
1e-5
1e-4
1.5e300 * 1.5e300
1e400
0.1 + 0.2
1.0 / 3
2.0 ** 0.5
1 / 0
1.0 / 0.0
0.0 / 0.0
1.0 // 0.0
1 // 0
1 % 0
123456789012345678.0
9223372036854775807
-9223372036854775808
9223372036854775807 + 1
1.0
100.0
1e22
1.5
true
false
not true
null
{a: true, b: false, c: 1.0, d: "x", e: [true, false]}
[1.0, -0.0, 1e16]
[1, 2.5]
{a: 1} | it.a
students | s => s.name
students.(s => s.name)
students.{s => n: s.name, c: s.cohort}
students[s => s.cohort > 2023]
{s => a: 1}
group(students, by: {cohort}, into: {n: count(it)})
group(students, by: {c: cohort})
flatten(courses.lectures)
flatten(courses.lectures).title
courses.lectures.title
count(students)
sum(students.cohort)
avg(students.cohort)
min(students.name)
max(students[cohort > 9999].cohort)
students.{*}
students.{*, x: 1}
students.{name: name}
students.{name}
students.{ name : cohort }
{a: 1, b: a + 1}
{a: 1, b: a + 1}.b
students.name.(it)
(students.name)
((1))
1 + 2 * 3
-(1)
- 1
students.cohort.(-it)
people
people.age
people.{name, a: age ?? 0}
people.(age!)
people.(has_value(age))
people.address
people.scores
marks
xs
ys
zs
rows
transcripts
five
flag
mark
single(people[name = "nobody"])
single(people[name = "nobody"]).age
[five, mark]
{a: mark, b: marks}
people.{*, s: scores ?? [1]}
rows.{name, w: weight * 1.0, m: mark / 2}
rows.weight
rows.(weight + mark)
rows.(mark + 0.5)
big
big + 0.5
big * 1.0
posts
posts.tags
xss
rows.bonus
rows.(bonus ?? 0.5)
sum(rows.weight)
avg(rows.mark)
rows.code
[rows.mark, [1.5]]
count(group(students, by: {cohort}).value)
group(students, by: {cohort}).value.name
group(students, by: {cohort}).(count(value))
students.{name, same: students[cohort = 2024].name}
courses.{title, n: count(lectures), l: lectures.{week, t: title}}
courses.(lectures.(labs))
[students, students]
[students.name, students.name]
{a: students, b: students}
students.name = "Ada"
students[name = "Ada" or name = "it's"]
any(students.(cohort > 1))
count(students, students)
group(students, by: {cohort}, into: {n: count(it)}, extra: 1)
1 +
students.nope
"unterminated
'single'
'''.strip('\n').split('\n')
out=[]
for q in qs:
    for c in ("university","optional","casts"):
        out.append([c,q])
out += [["university","{a: 1, -- c\n b: \"x\"}"],["university","students\n.name"],["university","\tstudents . name "],["university","students.{\n  n: name,\n  c: cohort\n}"]]
json.dump(out,open('/tmp/claude-0/s/013218108222/scratchpad/r/hand.json','w'))
print(len(out))
