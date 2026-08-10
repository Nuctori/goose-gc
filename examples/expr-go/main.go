// GOOSE 对比用：Go 版表达式求值器（expr-lang/expr 风格），与 Rust GOOSE 版
// （examples/expr_eval.rs）同语义、同输入、同输出格式。CI 中两者输出 diff 对比。
//
// 对比点：AST 在 Go 中由运行时 GC 管理；在 Rust 中由 GOOSE Island 管理
// （区域化分配 + 保守扫描保活 + 整体销毁）。
package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"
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
	opAdd, opSub, opMul, opDiv, opMod  = 0, 1, 2, 3, 4
	opEq, opNe, opLt, opLe, opGt, opGe = 5, 6, 7, 8, 9, 10
	opAnd, opOr                        = 11, 12
	opNeg, opNot                       = 20, 21
)

// ---- Value ----

type Value struct {
	kind int
	i    int64
	f    float64
	s    string
	b    bool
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

// ---- Compiler（AST → 字节码）+ VM（同 Rust 版架构）----

type OpKind int

const (
	vI OpKind = iota
	vF
	vStr
	vBool
	vIdent
	vAdd
	vSub
	vMul
	vDiv
	vMod
	vEq
	vNe
	vLt
	vLe
	vGt
	vGe
	vAnd
	vOr
	vNeg
	vNot
	vPop
	vJf
	vJmp
	vCall
	vHalt
)

type Op struct {
	k OpKind
	i int64
	f float64
	u uint32
}

type Program struct {
	code   []Op
	consts []string
}

func (c *Program) intern(s string) uint32 {
	for i, cs := range c.consts {
		if cs == s {
			return uint32(i)
		}
	}
	c.consts = append(c.consts, s)
	return uint32(len(c.consts) - 1)
}

func compile(n *Node, c *Program) {
	switch n.tag {
	case tagInt:
		c.code = append(c.code, Op{k: vI, i: n.i})
	case tagFloat:
		c.code = append(c.code, Op{k: vF, f: n.f})
	case tagStr:
		c.code = append(c.code, Op{k: vStr, u: c.intern(n.s)})
	case tagBool:
		c.code = append(c.code, Op{k: vBool, i: n.i})
	case tagIdent:
		c.code = append(c.code, Op{k: vIdent, u: c.intern(n.s)})
	case tagBin:
		compile(n.a, c)
		compile(n.b, c)
		switch n.op {
		case opAnd, opOr:
			jf := len(c.code)
			c.code = append(c.code, Op{k: vJf})
			compile(n.b, c)
			end := len(c.code)
			c.code[jf] = Op{k: vJf, u: uint32(end - jf)}
			if n.op == opAnd {
				c.code = append(c.code, Op{k: vAnd})
			} else {
				c.code = append(c.code, Op{k: vOr})
			}
		default:
			k := vHalt
			switch n.op {
			case opAdd:
				k = vAdd
			case opSub:
				k = vSub
			case opMul:
				k = vMul
			case opDiv:
				k = vDiv
			case opMod:
				k = vMod
			case opEq:
				k = vEq
			case opNe:
				k = vNe
			case opLt:
				k = vLt
			case opLe:
				k = vLe
			case opGt:
				k = vGt
			case opGe:
				k = vGe
			}
			c.code = append(c.code, Op{k: k})
		}
	case tagUn:
		compile(n.a, c)
		if n.op == opNeg {
			c.code = append(c.code, Op{k: vNeg})
		} else {
			c.code = append(c.code, Op{k: vNot})
		}
	case tagCond:
		compile(n.a, c)
		jf := len(c.code)
		c.code = append(c.code, Op{k: vJf})
		compile(n.b, c)
		j := len(c.code)
		c.code = append(c.code, Op{k: vJmp})
		elsePos := len(c.code)
		c.code[jf] = Op{k: vJf, u: uint32(elsePos - jf)}
		compile(n.c, c)
		c.code[j] = Op{k: vJmp, u: uint32(len(c.code) - j)}
	case tagCall:
		nargs := 0
		for cur := n.a; cur != nil; cur = cur.next {
			compile(cur.a, c)
			nargs++
		}
		c.code = append(c.code, Op{k: vStr, u: c.intern(n.s)})
		c.code = append(c.code, Op{k: vCall, u: uint32(nargs)})
	}
}

func compileAll(root *Node) *Program {
	c := &Program{}
	compile(root, c)
	c.code = append(c.code, Op{k: vHalt})
	return c
}

func run(p *Program, env map[string]Value) Value {
	var stack []Value
	pc := 0
	for pc < len(p.code) {
		op := p.code[pc]
		switch op.k {
		case vI:
			stack = append(stack, Value{kind: kindInt, i: op.i})
		case vF:
			stack = append(stack, Value{kind: kindFloat, f: op.f})
		case vStr:
			stack = append(stack, Value{kind: kindStr, s: p.consts[op.u]})
		case vBool:
			stack = append(stack, Value{kind: kindBool, b: op.i != 0})
		case vIdent:
			if v, ok := env[p.consts[op.u]]; ok {
				stack = append(stack, v)
			} else {
				stack = append(stack, Value{kind: kindNil})
			}
		case vCall:
			name := stack[len(stack)-1].s
			stack = stack[:len(stack)-1]
			args := make([]Value, op.u)
			for i := op.u; i > 0; i-- {
				args[i-1] = stack[len(stack)-1]
				stack = stack[:len(stack)-1]
			}
			var v Value
			switch name {
			case "f":
				v = Value{kind: kindInt, i: args[0].i * 2}
			case "add":
				v = Value{kind: kindInt, i: args[0].i + args[1].i}
			}
			stack = append(stack, v)
		case vAdd:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, arithBin(opAdd, l, r))
		case vSub:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, arithBin(opSub, l, r))
		case vMul:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, arithBin(opMul, l, r))
		case vDiv:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, arithBin(opDiv, l, r))
		case vMod:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			if l.kind == kindInt && r.kind == kindInt {
				stack = append(stack, Value{kind: kindInt, i: l.i % r.i})
			}
		case vEq:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: l == r})
		case vNe:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: !(l == r)})
		case vLt:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: cmpLt(l, r)})
		case vLe:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: !cmpLt(r, l)})
		case vGt:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: cmpLt(r, l)})
		case vGe:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: !cmpLt(l, r)})
		case vAnd:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: truthy(l) && truthy(r)})
		case vOr:
			r, l := stack[len(stack)-1], stack[len(stack)-2]
			stack = stack[:len(stack)-2]
			stack = append(stack, Value{kind: kindBool, b: truthy(l) || truthy(r)})
		case vNeg:
			v := stack[len(stack)-1]
			stack = stack[:len(stack)-1]
			if v.kind == kindInt {
				stack = append(stack, Value{kind: kindInt, i: -v.i})
			} else {
				stack = append(stack, Value{kind: kindFloat, f: -v.f})
			}
		case vNot:
			v := stack[len(stack)-1]
			stack = stack[:len(stack)-1]
			stack = append(stack, Value{kind: kindBool, b: !truthy(v)})
		case vPop:
			stack = stack[:len(stack)-1]
		case vJf:
			v := stack[len(stack)-1]
			stack = stack[:len(stack)-1]
			if !truthy(v) {
				pc += int(op.u)
				continue
			}
		case vJmp:
			pc += int(op.u)
			continue
		case vHalt:
			goto done
		}
		pc++
	}
done:
	if len(stack) == 0 {
		return Value{kind: kindNil}
	}
	return stack[len(stack)-1]
}

// ---- 主流程（输出格式与 Rust 版一致，CI diff 对比）----

func main() {
	if len(os.Args) > 1 && os.Args[1] == "--bench" {
		bench()
		return
	}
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
		prog := compileAll(root)
		fmt.Printf("%s = %s\n", c.expr, run(prog, c.env).fmt())
	}
	fmt.Printf("Go expr-eval: %d expressions evaluated (AST managed by runtime GC)\n", len(cases))
}

// 基准（与 Rust 版 --bench 同负载）：A=100 次解析+编译+执行；B=VM 2M 次
func bench() {
	t0 := time.Now()
	for i := 0; i < 100; i++ {
		src := fmt.Sprintf("%d + %d * 2", i, i)
		p := &parser{toks: tokenize(src)}
		root := p.parseExpr()
		prog := compileAll(root)
		_ = run(prog, nil)
	}
	fmt.Printf("bench A (100 次 解析+编译+执行): %v\n", time.Since(t0))

	p := &parser{toks: tokenize("(x + 1) * 2")}
	root := p.parseExpr()
	prog := compileAll(root)
	env := map[string]Value{"x": {kind: kindInt, i: 10}}
	t1 := time.Now()
	for i := 0; i < 2000000; i++ {
		_ = run(prog, env)
	}
	fmt.Printf("bench B (VM 2M 次执行): %v\n", time.Since(t1))
}
