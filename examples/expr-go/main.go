// GOOSE 对比用：Go 版表达式求值器（expr-lang/expr 风格），与 Rust GOOSE 版
// （examples/expr_eval.rs）同语义、同输入、同输出格式。CI 中两者输出 diff 对比。
//
// 对比点：AST 在 Go 中由运行时 GC 管理；在 Rust 中由 GOOSE Island 管理
// （区域化分配 + 保守扫描保活 + 整体销毁）。
package main

import (
	"fmt"
	"strconv"
	"strings"
)

// ---- AST（Go：struct 指针树，运行时 GC 管理）----

type Node struct {
	tag  int
	op   int
	i    int64
	f    float64
	s    string
	a, b *Node
	c    *Node
	next *Node
}

const (
	tagInt   = 0
	tagFloat = 1
	tagStr   = 2
	tagBool  = 3
	tagIdent = 4
	tagBin   = 5
	tagUn    = 6
	tagCond  = 7
	tagCall  = 8
)

const (
	opAdd, opSub, opMul, opDiv, opMod = 0, 1, 2, 3, 4
	opEq, opNe, opLt, opLe, opGt, opGe = 5, 6, 7, 8, 9, 10
	opAnd, opOr = 11, 12
	opNeg, opNot = 20, 21
)

// ---- Value ----

type Value struct {
	kind  int
	i     int64
	f     float64
	s     string
	b     bool
}

const (
	kindInt, kindFloat, kindStr, kindBool, kindNil = 0, 1, 2, 3, 4
)

func (v Value) fmt() string {
	switch v.kind {
	case kindInt:
		return strconv.FormatInt(v.i, 10)
	case kindFloat:
		return strconv.FormatFloat(v.f, 'g', -1, 64)
	case kindStr:
		return `"` + v.s + `"`
	case kindBool:
		return strconv.FormatBool(v.b)
	default:
		return "nil"
	}
}

// ---- Tokenizer ----

type tokKind int

const (
	tNumInt tokKind = iota
	tNumFloat
	tStr
	tIdent
	tOp
	tLParen
	tRParen
	tComma
	tQuestion
	tColon
	tEnd
)

type tok struct {
	k  tokKind
	i  int64
	f  float64
	s  string
	op string
}

func tokenize(src string) []tok {
	var out []tok
	for i := 0; i < len(src); {
		c := src[i]
		switch {
		case c == ' ' || c == '\t' || c == '\n':
			i++
		case c >= '0' && c <= '9':
			start := i
			for i < len(src) && ((src[i] >= '0' && src[i] <= '9') || src[i] == '.') {
				i++
			}
			ts := src[start:i]
			if strings.Contains(ts, ".") {
				f, _ := strconv.ParseFloat(ts, 64)
				out = append(out, tok{k: tNumFloat, f: f})
			} else {
				v, _ := strconv.ParseInt(ts, 10, 64)
				out = append(out, tok{k: tNumInt, i: v})
			}
		case c == '"':
			i++
			start := i
			for i < len(src) && src[i] != '"' {
				i++
			}
			out = append(out, tok{k: tStr, s: src[start:i]})
			i++
		case (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_':
			start := i
			for i < len(src) && ((src[i] >= 'a' && src[i] <= 'z') || (src[i] >= 'A' && src[i] <= 'Z') || src[i] == '_' || (src[i] >= '0' && src[i] <= '9')) {
				i++
			}
			out = append(out, tok{k: tIdent, s: src[start:i]})
		case c == '+':
			out = append(out, tok{k: tOp, op: "+"})
			i++
		case c == '-':
			out = append(out, tok{k: tOp, op: "-"})
			i++
		case c == '*':
			out = append(out, tok{k: tOp, op: "*"})
			i++
		case c == '/':
			out = append(out, tok{k: tOp, op: "/"})
			i++
		case c == '%':
			out = append(out, tok{k: tOp, op: "%"})
			i++
		case c == '=':
			out = append(out, tok{k: tOp, op: "=="})
			i += 2
		case c == '!':
			if i+1 < len(src) && src[i+1] == '=' {
				out = append(out, tok{k: tOp, op: "!="})
				i += 2
			} else {
				out = append(out, tok{k: tOp, op: "!"})
				i++
			}
		case c == '<':
			if i+1 < len(src) && src[i+1] == '=' {
				out = append(out, tok{k: tOp, op: "<="})
				i += 2
			} else {
				out = append(out, tok{k: tOp, op: "<"})
				i++
			}
		case c == '>':
			if i+1 < len(src) && src[i+1] == '=' {
				out = append(out, tok{k: tOp, op: ">="})
				i += 2
			} else {
				out = append(out, tok{k: tOp, op: ">"})
				i++
			}
		case c == '&':
			out = append(out, tok{k: tOp, op: "&&"})
			i += 2
		case c == '|':
			out = append(out, tok{k: tOp, op: "||"})
			i += 2
		case c == '(':
			out = append(out, tok{k: tLParen})
			i++
		case c == ')':
			out = append(out, tok{k: tRParen})
			i++
		case c == ',':
			out = append(out, tok{k: tComma})
			i++
		case c == '?':
			out = append(out, tok{k: tQuestion})
			i++
		case c == ':':
			out = append(out, tok{k: tColon})
			i++
		default:
			panic(fmt.Sprintf("unexpected char %q", c))
		}
	}
	out = append(out, tok{k: tEnd})
	return out
}

// ---- Pratt 解析器 ----

type parser struct {
	toks []tok
	pos  int
}

func (p *parser) peek() *tok { return &p.toks[p.pos] }

func (p *parser) node(tag, op int, i int64, f float64, s string, a, b, c, next *Node) *Node {
	return &Node{tag: tag, op: op, i: i, f: f, s: s, a: a, b: b, c: c, next: next}
}

func (p *parser) parseExpr() *Node { return p.parseTernary() }

func (p *parser) parseTernary() *Node {
	cond := p.parseBinary(0)
	if p.peek().k == tQuestion {
		p.pos++
		a := p.parseExpr()
		if p.peek().k != tColon {
			panic("expected :")
		}
		p.pos++
		b := p.parseExpr()
		return p.node(tagCond, 0, 0, 0, "", cond, a, b, nil)
	}
	return cond
}

func (p *parser) parseBinary(minPrec int) *Node {
	left := p.parseUnary()
	for {
		prec, op := 0, 0
		t := p.peek()
		if t.k != tOp {
			break
		}
		switch t.op {
		case "||":
			prec, op = 1, opOr
		case "&&":
			prec, op = 2, opAnd
		case "==", "!=":
			prec, op = 3, opEq
			if t.op == "!=" {
				op = opNe
			}
		case "<", "<=", ">", ">=":
			prec = 4
			switch t.op {
			case "<":
				op = opLt
			case "<=":
				op = opLe
			case ">":
				op = opGt
			default:
				op = opGe
			}
		case "+", "-":
			prec, op = 5, opAdd
			if t.op == "-" {
				op = opSub
			}
		case "*", "/", "%":
			prec, op = 6, opMul
			switch t.op {
			case "/":
				op = opDiv
			case "%":
				op = opMod
			}
		default:
			prec = -1
		}
		if prec < minPrec {
			break
		}
		p.pos++
		right := p.parseBinary(prec + 1)
		left = p.node(tagBin, op, 0, 0, "", left, right, nil, nil)
	}
	return left
}

func (p *parser) parseUnary() *Node {
	t := p.peek()
	if t.k == tOp && t.op == "-" {
		p.pos++
		x := p.parseUnary()
		return p.node(tagUn, opNeg, 0, 0, "", x, nil, nil, nil)
	}
	if t.k == tOp && t.op == "!" {
		p.pos++
		x := p.parseUnary()
		return p.node(tagUn, opNot, 0, 0, "", x, nil, nil, nil)
	}
	return p.parsePrimary()
}

func (p *parser) parsePrimary() *Node {
	t := p.toks[p.pos]
	p.pos++
	switch t.k {
	case tNumInt:
		return p.node(tagInt, 0, t.i, 0, "", nil, nil, nil, nil)
	case tNumFloat:
		return p.node(tagFloat, 0, 0, t.f, "", nil, nil, nil, nil)
	case tStr:
		return p.node(tagStr, 0, 0, 0, t.s, nil, nil, nil, nil)
	case tIdent:
		switch t.s {
		case "true":
			return p.node(tagBool, 0, 1, 0, "", nil, nil, nil, nil)
		case "false":
			return p.node(tagBool, 0, 0, 0, "", nil, nil, nil, nil)
		}
		if p.peek().k == tLParen {
			p.pos++
			var head, tail *Node
			if p.peek().k != tRParen {
				for {
					arg := p.parseExpr()
					cell := p.node(tagIdent, 0, 0, 0, "", arg, nil, nil, nil)
					if head == nil {
						head = cell
					} else {
						tail.next = cell
					}
					tail = cell
					if p.peek().k == tComma {
						p.pos++
					} else {
						break
					}
				}
			}
			if p.peek().k != tRParen {
				panic("expected )")
			}
			p.pos++
			return p.node(tagCall, 0, 0, 0, t.s, head, nil, nil, nil)
		}
		return p.node(tagIdent, 0, 0, 0, t.s, nil, nil, nil, nil)
	case tLParen:
		e := p.parseExpr()
		if p.peek().k != tRParen {
			panic("expected )")
		}
		p.pos++
		return e
	default:
		panic(fmt.Sprintf("unexpected token %+v", t))
	}
}

// ---- 求值器 ----

func eval(n *Node, env map[string]Value) Value {
	if n == nil {
		return Value{kind: kindNil}
	}
	switch n.tag {
	case tagInt:
		return Value{kind: kindInt, i: n.i}
	case tagFloat:
		return Value{kind: kindFloat, f: n.f}
	case tagStr:
		return Value{kind: kindStr, s: n.s}
	case tagBool:
		return Value{kind: kindBool, b: n.i != 0}
	case tagIdent:
		if v, ok := env[n.s]; ok {
			return v
		}
		return Value{kind: kindNil}
	case tagBin:
		l, r := eval(n.a, env), eval(n.b, env)
		switch n.op {
		case opAdd:
			return arithBin(opAdd, l, r)
		case opSub:
			return arithBin(opSub, l, r)
		case opMul:
			return arithBin(opMul, l, r)
		case opDiv:
			return arithBin(opDiv, l, r)
		case opMod:
			if l.kind == kindInt && r.kind == kindInt {
				return Value{kind: kindInt, i: l.i % r.i}
			}
			panic("type error")
		case opEq:
			return Value{kind: kindBool, b: l == r}
		case opNe:
			return Value{kind: kindBool, b: !(l == r)}
		case opLt:
			return Value{kind: kindBool, b: cmpLt(l, r)}
		case opLe:
			return Value{kind: kindBool, b: !cmpLt(r, l)}
		case opGt:
			return Value{kind: kindBool, b: cmpLt(r, l)}
		case opGe:
			return Value{kind: kindBool, b: !cmpLt(l, r)}
		case opAnd:
			return Value{kind: kindBool, b: truthy(l) && truthy(r)}
		case opOr:
			return Value{kind: kindBool, b: truthy(l) || truthy(r)}
		}
	case tagUn:
		x := eval(n.a, env)
		switch n.op {
		case opNeg:
			if x.kind == kindInt {
				return Value{kind: kindInt, i: -x.i}
			}
			if x.kind == kindFloat {
				return Value{kind: kindFloat, f: -x.f}
			}
			panic("type error")
		case opNot:
			return Value{kind: kindBool, b: !truthy(x)}
		}
	case tagCond:
		if truthy(eval(n.a, env)) {
			return eval(n.b, env)
		}
		return eval(n.c, env)
	case tagCall:
		var args []Value
		for cur := n.a; cur != nil; cur = cur.next {
			args = append(args, eval(cur.a, env))
		}
		switch n.s {
		case "f":
			return Value{kind: kindInt, i: args[0].i * 2}
		case "add":
			return Value{kind: kindInt, i: args[0].i + args[1].i}
		}
		panic("unknown function " + n.s)
	}
	panic("unknown node")
}

func arithBin(op int, l, r Value) Value {
	if op == opAdd && l.kind == kindStr && r.kind == kindStr {
		return Value{kind: kindStr, s: l.s + r.s}
	}
	li, ri := 0.0, 0.0
	if l.kind == kindInt {
		li = float64(l.i)
	} else if l.kind == kindFloat {
		li = l.f
	} else {
		panic("type error")
	}
	if r.kind == kindInt {
		ri = float64(r.i)
	} else if r.kind == kindFloat {
		ri = r.f
	} else {
		panic("type error")
	}
	var fi float64
	switch op {
	case opAdd:
		fi = li + ri
	case opSub:
		fi = li - ri
	case opMul:
		fi = li * ri
	case opDiv:
		fi = li / ri
	}
	if l.kind == kindInt && r.kind == kindInt {
		return Value{kind: kindInt, i: int64(fi)}
	}
	return Value{kind: kindFloat, f: fi}
}

func truthy(v Value) bool {
	switch v.kind {
	case kindBool:
		return v.b
	case kindNil:
		return false
	}
	return true
}

func cmpLt(a, b Value) bool {
	switch {
	case a.kind == kindInt && b.kind == kindInt:
		return a.i < b.i
	case a.kind == kindFloat && b.kind == kindFloat:
		return a.f < b.f
	case a.kind == kindStr && b.kind == kindStr:
		return a.s < b.s
	}
	panic("type error")
}

// ---- 主流程（输出格式与 Rust 版一致，CI diff 对比）----

func main() {
	cases := []struct {
		expr string
		env  map[string]Value
	}{
		{"1 + 2 * 3", nil},
		{"(1 + 2) * 3", nil},
		{"10 / 4", nil},
		{"10 % 3", nil},
		{"-5 + 3", nil},
		{"1.5 * 2", nil},
		{`"hello" + " world"`, nil},
		{`"a" == "a"`, nil},
		{"3 < 5 && 2 >= 2", nil},
		{"!true", nil},
		{`true ? "yes" : "no"`, nil},
		{"x * 2 + 1", map[string]Value{"x": {kind: kindInt, i: 10}}},
		{"f(3) + 1", nil},
		{"add(2, 5) * 3", nil},
	}
	for _, c := range cases {
		p := &parser{toks: tokenize(c.expr)}
		root := p.parseExpr()
		fmt.Printf("%s = %s\n", c.expr, eval(root, c.env).fmt())
	}
	fmt.Printf("Go expr-eval: %d expressions evaluated (AST managed by runtime GC)\n", len(cases))
}
