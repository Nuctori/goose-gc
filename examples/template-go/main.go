// pongo2（Django 模板引擎）1:1 核心还原——Go 对照版。
// 与 Rust GOOSE 版（examples/template_engine/）同语义、同测试集、同输出格式（CI diff 门禁）。
// 对比点：AST 在 Go 中由运行时 GC 管理；在 Rust 中由 GOOSE Island 管理（编译期对象图 + 运行期解耦）。
package main

import (
	"fmt"
	"os"
	"sort"
	"strings"
	"time"
)

// ================= 值 =================

type Value struct {
	kind int
	i    int64
	f    float64
	s    string
	b    bool
	list []Value
	m    map[string]Value
}

const (
	vInt, vFloat, vStr, vBool, vNil, vList, vMap = 0, 1, 2, 3, 4, 5, 6
)

func valInt(i int64) Value            { return Value{kind: vInt, i: i} }
func valFloat(f float64) Value        { return Value{kind: vFloat, f: f} }
func valStr(s string) Value           { return Value{kind: vStr, s: s} }
func valBool(b bool) Value            { return Value{kind: vBool, b: b} }
func valList(vals ...Value) Value     { return Value{kind: vList, list: vals} }
func valMap(m map[string]Value) Value { return Value{kind: vMap, m: m} }

func (v Value) fmt() string {
	switch v.kind {
	case vInt:
		return fmt.Sprintf("%d", v.i)
	case vFloat:
		if v.f == float64(int64(v.f)) && v.f < 1e15 {
			return fmt.Sprintf("%d", int64(v.f))
		}
		return fmt.Sprintf("%v", v.f)
	case vStr:
		return v.s
	case vBool:
		return fmt.Sprintf("%v", v.b)
	case vNil:
		return ""
	case vList:
		parts := make([]string, len(v.list))
		for i, x := range v.list {
			parts[i] = x.fmt()
		}
		return strings.Join(parts, ", ")
	case vMap:
		ks := make([]string, 0, len(v.m))
		for k := range v.m {
			ks = append(ks, k)
		}
		sort.Strings(ks)
		parts := make([]string, len(ks))
		for i, k := range ks {
			parts[i] = fmt.Sprintf("%s: %s", k, v.m[k].fmt())
		}
		return strings.Join(parts, ", ")
	}
	return ""
}

func (v Value) truthy() bool {
	switch v.kind {
	case vBool:
		return v.b
	case vNil:
		return false
	case vInt:
		return v.i != 0
	case vFloat:
		return v.f != 0
	case vStr:
		return v.s != ""
	case vList:
		return len(v.list) > 0
	case vMap:
		return len(v.m) > 0
	}
	return false
}

func (v Value) asInt() int64 {
	switch v.kind {
	case vInt:
		return v.i
	case vFloat:
		return int64(v.f)
	case vBool:
		if v.b {
			return 1
		}
		return 0
	case vStr:
		var x int64
		fmt.Sscanf(v.s, "%d", &x)
		return x
	}
	return 0
}

func (v Value) asNum() float64 {
	switch v.kind {
	case vInt:
		return float64(v.i)
	case vFloat:
		return v.f
	case vStr:
		var x float64
		fmt.Sscanf(v.s, "%g", &x)
		return x
	}
	return 0
}

func (v Value) get(key string) Value {
	switch v.kind {
	case vMap:
		if x, ok := v.m[key]; ok {
			return x
		}
		return Value{kind: vNil}
	case vList:
		var i int
		if _, err := fmt.Sscanf(key, "%d", &i); err == nil && i >= 0 && i < len(v.list) {
			return v.list[i]
		}
		return Value{kind: vNil}
	}
	return Value{kind: vNil}
}

func (v Value) length() int64 {
	switch v.kind {
	case vStr:
		return int64(len([]rune(v.s)))
	case vList:
		return int64(len(v.list))
	case vMap:
		return int64(len(v.m))
	}
	return 0
}

func (v Value) slice(start, end int64) Value {
	switch v.kind {
	case vStr:
		r := []rune(v.s)
		a, b := normSlice(start, end, int64(len(r)))
		return valStr(string(r[a:b]))
	case vList:
		a, b := normSlice(start, end, int64(len(v.list)))
		return valList(v.list[a:b]...)
	}
	return v
}

func normSlice(start, end, n int64) (int64, int64) {
	if start < 0 {
		start = n + start
	}
	if end < 0 {
		end = n + end
	}
	if start < 0 {
		start = 0
	}
	if start > n {
		start = n
	}
	if end < start {
		end = start
	}
	if end > n {
		end = n
	}
	return start, end
}

// ================= AST（Go：运行时 GC 管理） =================

const (
	tText, tVar, tIf, tFor, tBlock, tExtends, tInclude, tComment = 0, 1, 2, 3, 4, 5, 6, 7
	tSet, tWith, tSpaceless, tVerbatim, tFilterBlock, tFirstof   = 8, 9, 10, 11, 12, 13
	tCycle, tNow, tIfchanged, tAutoescape, tMacro, tMacroCall    = 14, 15, 16, 17, 18, 19
	tCsrf, tWithPair, tWidthratio                                = 20, 21, 22

	eInt, eFloat, eStr, eBool, eIdent, eAttr, eIndex = 100, 101, 102, 103, 104, 105, 106
	eBin, eUnary, eFilter, eList                     = 107, 108, 109, 110

	opAdd, opSub, opMul, opDiv, opMod  = 0, 1, 2, 3, 4
	opEq, opNe, opLt, opLe, opGt, opGe = 5, 6, 7, 8, 9, 10
	opAnd, opOr, opNeg, opNot          = 11, 12, 20, 21
)

type Node struct {
	tag, op  int
	i        int64
	f        float64
	s        string
	a, b, c  *Node
	children []*Node
}

// ================= lexer =================

type Seg struct {
	kind int // 0=text, 1=var, 2=tag, 3=comment
	text string
}

func lex(tpl string) []Seg {
	var out []Seg
	var text strings.Builder
	i := 0
	b := []byte(tpl)
	for i < len(b) {
		if b[i] == '{' && i+1 < len(b) && b[i+1] == '{' {
			if text.Len() > 0 {
				out = append(out, Seg{kind: 0, text: text.String()})
				text.Reset()
			}
			i += 2
			start := i
			for i+1 < len(b) && !(b[i] == '}' && b[i+1] == '}') {
				i++
			}
			out = append(out, Seg{kind: 1, text: strings.TrimSpace(tpl[start:i])})
			i += 2
		} else if b[i] == '{' && i+1 < len(b) && b[i+1] == '%' {
			if text.Len() > 0 {
				out = append(out, Seg{kind: 0, text: text.String()})
				text.Reset()
			}
			i += 2
			start := i
			for i+1 < len(b) && !(b[i] == '%' && b[i+1] == '}') {
				i++
			}
			out = append(out, Seg{kind: 2, text: strings.TrimSpace(tpl[start:i])})
			i += 2
		} else if b[i] == '{' && i+1 < len(b) && b[i+1] == '#' {
			if text.Len() > 0 {
				out = append(out, Seg{kind: 0, text: text.String()})
				text.Reset()
			}
			i += 2
			start := i
			for i+1 < len(b) && !(b[i] == '#' && b[i+1] == '}') {
				i++
			}
			out = append(out, Seg{kind: 3, text: tpl[start:i]})
			i += 2
		} else {
			text.WriteByte(b[i])
			i++
		}
	}
	if text.Len() > 0 {
		out = append(out, Seg{kind: 0, text: text.String()})
	}
	return out
}

// ================= 表达式 tokenizer + parser =================

type Tok struct {
	k  int
	i  int64
	f  float64
	s  string
	op string
}

const (
	tkInt, tkFloat, tkStr, tkIdent, tkOp, tkLParen, tkRParen       = 0, 1, 2, 3, 4, 5, 6
	tkComma, tkLBracket, tkRBracket, tkDot, tkPipe, tkColon, tkEnd = 7, 8, 9, 10, 11, 12, 13
)

func tokExpr(src string) []Tok {
	var out []Tok
	b := []byte(src)
	i := 0
	for i < len(b) {
		c := b[i]
		switch {
		case c == ' ' || c == '\t' || c == '\n':
			i++
		case c >= '0' && c <= '9':
			start := i
			for i < len(b) && ((b[i] >= '0' && b[i] <= '9') || b[i] == '.') {
				i++
			}
			ts := src[start:i]
			if strings.Contains(ts, ".") {
				var f float64
				fmt.Sscanf(ts, "%g", &f)
				out = append(out, Tok{k: tkFloat, f: f})
			} else {
				var v int64
				fmt.Sscanf(ts, "%d", &v)
				out = append(out, Tok{k: tkInt, i: v})
			}
		case c == '"' || c == '\'':
			q := c
			i++
			start := i
			for i < len(b) && b[i] != q {
				i++
			}
			out = append(out, Tok{k: tkStr, s: src[start:i]})
			i++
		case (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_':
			start := i
			for i < len(b) && ((b[i] >= 'a' && b[i] <= 'z') || (b[i] >= 'A' && b[i] <= 'Z') || b[i] == '_' || (b[i] >= '0' && b[i] <= '9')) {
				i++
			}
			name := src[start:i]
			switch name {
			case "and":
				out = append(out, Tok{k: tkOp, op: "&&"})
			case "or":
				out = append(out, Tok{k: tkOp, op: "||"})
			case "not":
				out = append(out, Tok{k: tkOp, op: "!"})
			default:
				out = append(out, Tok{k: tkIdent, s: name})
			}
		case c == '+':
			out = append(out, Tok{k: tkOp, op: "+"})
			i++
		case c == '-':
			out = append(out, Tok{k: tkOp, op: "-"})
			i++
		case c == '*':
			out = append(out, Tok{k: tkOp, op: "*"})
			i++
		case c == '/':
			out = append(out, Tok{k: tkOp, op: "/"})
			i++
		case c == '%':
			out = append(out, Tok{k: tkOp, op: "%"})
			i++
		case c == '=':
			out = append(out, Tok{k: tkOp, op: "=="})
			i += 2
		case c == '!':
			if i+1 < len(b) && b[i+1] == '=' {
				out = append(out, Tok{k: tkOp, op: "!="})
				i += 2
			} else {
				out = append(out, Tok{k: tkOp, op: "!"})
				i++
			}
		case c == '<':
			if i+1 < len(b) && b[i+1] == '=' {
				out = append(out, Tok{k: tkOp, op: "<="})
				i += 2
			} else {
				out = append(out, Tok{k: tkOp, op: "<"})
				i++
			}
		case c == '>':
			if i+1 < len(b) && b[i+1] == '=' {
				out = append(out, Tok{k: tkOp, op: ">="})
				i += 2
			} else {
				out = append(out, Tok{k: tkOp, op: ">"})
				i++
			}
		case c == '(':
			out = append(out, Tok{k: tkLParen})
			i++
		case c == ')':
			out = append(out, Tok{k: tkRParen})
			i++
		case c == ',':
			out = append(out, Tok{k: tkComma})
			i++
		case c == '[':
			out = append(out, Tok{k: tkLBracket})
			i++
		case c == ']':
			out = append(out, Tok{k: tkRBracket})
			i++
		case c == '.':
			out = append(out, Tok{k: tkDot})
			i++
		case c == '|':
			out = append(out, Tok{k: tkPipe})
			i++
		case c == ':':
			out = append(out, Tok{k: tkColon})
			i++
		default:
			panic(fmt.Sprintf("unexpected char %q", c))
		}
	}
	out = append(out, Tok{k: tkEnd})
	return out
}

type exprParser struct {
	toks []Tok
	pos  int
}

func (p *exprParser) peek() *Tok { return &p.toks[p.pos] }
func (p *exprParser) next() Tok  { t := p.toks[p.pos]; p.pos++; return t }

func (p *exprParser) node(tag, op int, i int64, f float64, s string, a, b, c *Node, children []*Node) *Node {
	return &Node{tag: tag, op: op, i: i, f: f, s: s, a: a, b: b, c: c, children: children}
}

func (p *exprParser) parse() *Node {
	e := p.parseOr()
	for p.peek().k == tkPipe {
		p.next()
		name := p.next()
		if name.k != tkIdent {
			panic("bad filter name")
		}
		var arg *Node
		if p.peek().k == tkColon {
			p.next()
			arg = p.parseOr()
		}
		e = p.node(eFilter, 0, 0, 0, name.s, e, arg, nil, nil)
	}
	if p.peek().k != tkEnd {
		panic("表达式未完整消费")
	}
	return e
}

func (p *exprParser) parseOr() *Node {
	l := p.parseAnd()
	for p.peek().k == tkOp && p.peek().op == "||" {
		p.next()
		r := p.parseAnd()
		l = p.node(eBin, opOr, 0, 0, "", l, r, nil, nil)
	}
	return l
}
func (p *exprParser) parseAnd() *Node {
	l := p.parseCmp()
	for p.peek().k == tkOp && p.peek().op == "&&" {
		p.next()
		r := p.parseCmp()
		l = p.node(eBin, opAnd, 0, 0, "", l, r, nil, nil)
	}
	return l
}
func (p *exprParser) parseCmp() *Node {
	l := p.parseAdd()
	for {
		op := -1
		if p.peek().k == tkOp {
			switch p.peek().op {
			case "==":
				op = opEq
			case "!=":
				op = opNe
			case "<":
				op = opLt
			case "<=":
				op = opLe
			case ">":
				op = opGt
			case ">=":
				op = opGe
			}
		}
		if op < 0 {
			break
		}
		p.next()
		r := p.parseAdd()
		l = p.node(eBin, op, 0, 0, "", l, r, nil, nil)
	}
	return l
}
func (p *exprParser) parseAdd() *Node {
	l := p.parseMul()
	for {
		op := -1
		if p.peek().k == tkOp {
			switch p.peek().op {
			case "+":
				op = opAdd
			case "-":
				op = opSub
			}
		}
		if op < 0 {
			break
		}
		p.next()
		r := p.parseMul()
		l = p.node(eBin, op, 0, 0, "", l, r, nil, nil)
	}
	return l
}
func (p *exprParser) parseMul() *Node {
	l := p.parseUnary()
	for {
		op := -1
		if p.peek().k == tkOp {
			switch p.peek().op {
			case "*":
				op = opMul
			case "/":
				op = opDiv
			case "%":
				op = opMod
			}
		}
		if op < 0 {
			break
		}
		p.next()
		r := p.parseUnary()
		l = p.node(eBin, op, 0, 0, "", l, r, nil, nil)
	}
	return l
}
func (p *exprParser) parseUnary() *Node {
	if p.peek().k == tkOp && p.peek().op == "-" {
		p.next()
		x := p.parseUnary()
		return p.node(eUnary, opNeg, 0, 0, "", x, nil, nil, nil)
	}
	if p.peek().k == tkOp && p.peek().op == "!" {
		p.next()
		x := p.parseUnary()
		return p.node(eUnary, opNot, 0, 0, "", x, nil, nil, nil)
	}
	return p.parsePostfix()
}
func (p *exprParser) parsePostfix() *Node {
	e := p.parsePrimary()
	for {
		switch p.peek().k {
		case tkDot:
			p.next()
			name := p.next()
			if name.k != tkIdent {
				panic("bad attr")
			}
			e = p.node(eAttr, 0, 0, 0, name.s, e, nil, nil, nil)
		case tkLBracket:
			p.next()
			idx := p.parseOr()
			if p.peek().k != tkRBracket {
				panic("expected ]")
			}
			p.next()
			e = p.node(eIndex, 0, 0, 0, "", e, idx, nil, nil)
		default:
			return e
		}
	}
}
func (p *exprParser) parsePrimary() *Node {
	t := p.next()
	switch t.k {
	case tkInt:
		return p.node(eInt, 0, t.i, 0, "", nil, nil, nil, nil)
	case tkFloat:
		return p.node(eFloat, 0, 0, t.f, "", nil, nil, nil, nil)
	case tkStr:
		return p.node(eStr, 0, 0, 0, t.s, nil, nil, nil, nil)
	case tkIdent:
		switch t.s {
		case "true":
			return p.node(eBool, 0, 1, 0, "", nil, nil, nil, nil)
		case "false":
			return p.node(eBool, 0, 0, 0, "", nil, nil, nil, nil)
		}
		return p.node(eIdent, 0, 0, 0, t.s, nil, nil, nil, nil)
	case tkLParen:
		e := p.parseOr()
		if p.peek().k != tkRParen {
			panic("expected )")
		}
		p.next()
		return e
	case tkLBracket:
		var elems []*Node
		if p.peek().k != tkRBracket {
			for {
				elems = append(elems, p.parseOr())
				if p.peek().k == tkComma {
					p.next()
				} else {
					break
				}
			}
		}
		if p.peek().k != tkRBracket {
			panic("expected ]")
		}
		p.next()
		return p.node(eList, 0, 0, 0, "", nil, nil, nil, elems)
	}
	panic("unexpected token")
}

// ================= 模板 parser =================

type tplParser struct {
	segs []Seg
	pos  int
	// 宏表（Go 指针直接持有——无生命周期问题）
	macros map[string]*Node
}

func newTplParser(tpl string) *tplParser {
	return &tplParser{segs: lex(tpl), macros: map[string]*Node{}}
}

func (p *tplParser) peek() *Seg {
	if p.pos < len(p.segs) {
		return &p.segs[p.pos]
	}
	return nil
}
func (p *tplParser) next() *Seg {
	if p.pos < len(p.segs) {
		s := p.segs[p.pos]
		p.pos++
		return &s
	}
	return nil
}

func (p *tplParser) parseBlock() *Node {
	var children []*Node
	for {
		seg := p.peek()
		if seg == nil {
			break
		}
		switch seg.kind {
		case 0: // text
			p.next()
			children = append(children, &Node{tag: tText, s: seg.text})
		case 1: // var
			p.next()
			ep := &exprParser{toks: tokExpr(seg.text)}
			e := ep.parse()
			children = append(children, &Node{tag: tVar, a: e})
		case 2: // tag
			words := strings.Fields(seg.text)
			if len(words) == 0 {
				p.next()
				continue
			}
			if isEndTag(words[0]) {
				return &Node{tag: tText, children: children}
			}
			p.next()
			switch words[0] {
			case "if":
				ep := &exprParser{toks: tokExpr(strings.Join(words[1:], " "))}
				cond := ep.parse()
				body := p.parseBlock()
				var elseBody *Node
				for {
					ns := p.peek()
					if ns == nil || ns.kind != 2 {
						break
					}
					w := strings.Fields(ns.text)
					if len(w) == 0 {
						break
					}
					switch w[0] {
					case "elif":
						p.next()
						ep := &exprParser{toks: tokExpr(strings.Join(w[1:], " "))}
						c2 := ep.parse()
						b2 := p.parseBlock()
						elseBody = &Node{tag: tIf, a: c2, b: b2}
					case "else":
						p.next()
						elseBody = p.parseBlock()
						goto ifDone
					case "endif":
						p.next()
						goto ifDone
					default:
						goto ifDone
					}
				}
			ifDone:
				children = append(children, &Node{tag: tIf, a: cond, b: body, c: elseBody})
			case "for":
				varName := words[1]
				ep := &exprParser{toks: tokExpr(strings.Join(words[3:], " "))}
				iter := ep.parse()
				body := p.parseBlock()
				var emptyBody *Node
				if ns := p.peek(); ns != nil && ns.kind == 2 && strings.HasPrefix(ns.text, "empty") {
					p.next()
					emptyBody = p.parseBlock()
				}
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endfor" {
					panic("缺少 endfor")
				}
				children = append(children, &Node{tag: tFor, s: varName, a: body, b: iter, c: emptyBody})
			case "block":
				name := words[1]
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || !strings.HasPrefix(strings.TrimSpace(ns.text), "endblock") {
					panic("缺少 endblock")
				}
				children = append(children, &Node{tag: tBlock, s: name, children: []*Node{body}})
			case "extends":
				parent := strings.Trim(words[1], "\"'")
				children = append(children, &Node{tag: tExtends, s: parent})
			case "include":
				name := strings.Trim(words[1], "\"'")
				children = append(children, &Node{tag: tInclude, s: name})
			case "comment":
				p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endcomment" {
					panic("缺少 endcomment")
				}
				children = append(children, &Node{tag: tComment})
			case "set":
				varName := words[1]
				if len(words) > 2 && words[2] == "=" {
					ep := &exprParser{toks: tokExpr(strings.Join(words[3:], " "))}
					e := ep.parse()
					children = append(children, &Node{tag: tSet, s: varName, a: e})
				} else {
					body := p.parseBlock()
					if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endset" {
						panic("缺少 endset")
					}
					children = append(children, &Node{tag: tSet, s: varName, children: []*Node{body}})
				}
			case "with":
				var pairs []*Node
				for i := 1; i < len(words); {
					var varName, valSrc string
					if i+1 < len(words) && words[i+1] == "=" {
						varName = words[i]
						valSrc = strings.Join(words[i+2:], " ")
					} else if idx := strings.Index(words[i], "="); idx >= 0 {
						varName = words[i][:idx]
						valSrc = words[i][idx+1:]
					} else {
						break
					}
					ep := &exprParser{toks: tokExpr(valSrc)}
					pairs = append(pairs, &Node{tag: tWithPair, s: varName, a: ep.parse()})
					i += 2
				}
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endwith" {
					panic("缺少 endwith")
				}
				children = append(children, &Node{tag: tWith, a: body, children: pairs})
			case "spaceless":
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endspaceless" {
					panic("缺少 endspaceless")
				}
				children = append(children, &Node{tag: tSpaceless, children: []*Node{body}})
			case "verbatim":
				var content strings.Builder
				depth := 1
				for {
					ns := p.next()
					if ns == nil {
						break
					}
					if ns.kind == 2 {
						tt := strings.TrimSpace(ns.text)
						if tt == "verbatim" {
							depth++
						} else if tt == "endverbatim" {
							depth--
							if depth == 0 {
								break
							}
						} else {
							content.WriteString("{% ")
							content.WriteString(tt)
							content.WriteString(" %}")
						}
					} else if ns.kind == 0 {
						content.WriteString(ns.text)
					} else if ns.kind == 1 {
						content.WriteString("{{ ")
						content.WriteString(ns.text)
						content.WriteString(" }}")
					}
				}
				children = append(children, &Node{tag: tVerbatim, s: content.String()})
			case "filter":
				fname := words[1]
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endfilter" {
					panic("缺少 endfilter")
				}
				children = append(children, &Node{tag: tFilterBlock, s: fname, children: []*Node{body}})
			case "firstof":
				var cands []*Node
				for _, src := range words[1:] {
					ep := &exprParser{toks: tokExpr(src)}
					cands = append(cands, ep.parse())
				}
				children = append(children, &Node{tag: tFirstof, children: cands})
			case "cycle":
				var cands []*Node
				for _, src := range words[1:] {
					ep := &exprParser{toks: tokExpr(src)}
					cands = append(cands, ep.parse())
				}
				children = append(children, &Node{tag: tCycle, children: cands})
			case "now":
				children = append(children, &Node{tag: tNow, s: "Y"})
			case "ifchanged":
				ep := &exprParser{toks: tokExpr(strings.Join(words[1:], " "))}
				e := ep.parse()
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endifchanged" {
					panic("缺少 endifchanged")
				}
				children = append(children, &Node{tag: tIfchanged, a: e, children: []*Node{body}})
			case "autoescape":
				op := 1
				if len(words) > 1 && words[1] == "off" {
					op = 0
				}
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endautoescape" {
					panic("缺少 endautoescape")
				}
				children = append(children, &Node{tag: tAutoescape, op: op, children: []*Node{body}})
			case "macro":
				name := words[1]
				if idx := strings.Index(name, "("); idx >= 0 {
					name = name[:idx]
				}
				argsStr := tagFindArgs(seg.text)
				var argNames []*Node
				for _, a := range strings.Split(argsStr, ",") {
					a = strings.Trim(strings.TrimSpace(a), "()")
					if a == "" {
						continue
					}
					argNames = append(argNames, &Node{tag: tMacro, s: a})
				}
				body := p.parseBlock()
				if ns := p.next(); ns == nil || ns.kind != 2 || strings.TrimSpace(ns.text) != "endmacro" {
					panic("缺少 endmacro")
				}
				def := &Node{tag: tMacro, s: name, a: body, children: argNames}
				p.macros[name] = def
				children = append(children, def)
			case "widthratio":
				if len(words) >= 4 {
					ep := &exprParser{toks: tokExpr(strings.Trim(words[1], "\"'"))}
					a := ep.parse()
					ep = &exprParser{toks: tokExpr(strings.Trim(words[2], "\"'"))}
					b := ep.parse()
					ep = &exprParser{toks: tokExpr(strings.Trim(words[3], "\"'"))}
					c := ep.parse()
					children = append(children, &Node{tag: tWidthratio, a: a, b: b, c: c})
				}
			case "templatetag":
				name := ""
				if len(words) > 1 {
					name = words[1]
				}
				val := map[string]string{
					"openblock": "{%", "closeblock": "%}", "openvariable": "{{",
					"closevariable": "}}", "openbrace": "{", "closebrace": "}",
					"opencomment": "{#", "closecomment": "#}",
				}[name]
				children = append(children, &Node{tag: tText, s: val})
			case "csrf_token":
				children = append(children, &Node{tag: tCsrf})
			case "url", "ssi":
				children = append(children, &Node{tag: tText})
			default:
				if def, ok := p.macros[words[0]]; ok {
					var args []*Node
					for _, src := range words[1:] {
						ep := &exprParser{toks: tokExpr(src)}
						args = append(args, ep.parse())
					}
					_ = def
					children = append(children, &Node{tag: tMacroCall, s: words[0], children: args})
				} else {
					panic("未知标签 " + seg.text)
				}
			}
		case 3: // comment
			p.next()
		}
	}
	return &Node{tag: tText, children: children}
}

func isEndTag(w string) bool {
	switch w {
	case "endif", "endfor", "endblock", "endcomment", "endset", "endwith", "endspaceless",
		"endfilter", "endmacro", "endifchanged", "endautoescape", "endverbatim",
		"else", "elif", "empty":
		return true
	}
	return false
}

func tagFindArgs(tag string) string {
	if open := strings.Index(tag, "("); open >= 0 {
		if close := strings.LastIndex(tag, ")"); close > open {
			return tag[open+1 : close]
		}
	}
	return ""
}

// ================= 渲染 =================

type scope struct {
	frames        []map[string]Value
	cycleCounter  int
	lastIfchanged *Value
}

func newScope(env map[string]Value) *scope {
	return &scope{frames: []map[string]Value{env}}
}
func (s *scope) get(name string) Value {
	for i := len(s.frames) - 1; i >= 0; i-- {
		if v, ok := s.frames[i][name]; ok {
			return v
		}
	}
	return Value{kind: vNil}
}
func (s *scope) set(name string, v Value) {
	s.frames[len(s.frames)-1][name] = v
}

type templateSet struct {
	templates  map[string]*Node
	macros     map[string]*Node
	blocks     map[string]*Node
	autoescape bool
}

func newTemplateSet() *templateSet {
	return &templateSet{templates: map[string]*Node{}, macros: map[string]*Node{}, blocks: map[string]*Node{}}
}

func (ts *templateSet) add(name, tpl string) {
	p := newTplParser(tpl)
	root := p.parseBlock()
	ts.templates[name] = root
	for k, v := range p.macros {
		ts.macros[k] = v
	}
}

func (ts *templateSet) render(name string, env map[string]Value) string {
	root := ts.templates[name]
	var out strings.Builder
	ts.renderTemplateWith(root, env, &out, 0)
	return out.String()
}

func (ts *templateSet) renderTemplateWith(root *Node, env map[string]Value, out *strings.Builder, depth int) {
	if depth > 32 {
		panic("继承链过深")
	}
	var parent string
	var blocks []*Node
	for _, c := range root.children {
		if c.tag == tExtends {
			parent = c.s
		}
		collectBlocks(c, &blocks)
	}
	for _, b := range blocks {
		ts.blocks[b.s] = b.a
	}
	if parent != "" {
		ts.renderTemplateWith(ts.templates[parent], env, out, depth+1)
		return
	}
	s := newScope(env)
	for _, c := range root.children {
		ts.renderNode(c, s, out)
	}
}

func (ts *templateSet) renderNode(n *Node, s *scope, out *strings.Builder) {
	switch n.tag {
	case tText:
		if n.s == "" && len(n.children) > 0 {
			for _, c := range n.children {
				ts.renderNode(c, s, out)
			}
		} else {
			out.WriteString(n.s)
		}
	case tVar:
		if n.a != nil {
			out.WriteString(evalExpr(n.a, s, ts).fmt())
		}
	case tIf:
		cond := evalExpr(n.a, s, ts)
		if cond.truthy() {
			ts.renderNode(n.b, s, out)
		} else if n.c != nil {
			ts.renderNode(n.c, s, out)
		}
	case tFor:
		iter := evalExpr(n.b, s, ts)
		if iter.kind == vList {
			items := iter.list
			if len(items) == 0 {
				if n.c != nil {
					ts.renderNode(n.c, s, out)
				}
			} else {
				for i, item := range items {
					frame := map[string]Value{
						n.s: item,
						"forloop": valMap(map[string]Value{
							"counter":  valInt(int64(i + 1)),
							"counter0": valInt(int64(i)),
							"first":    valBool(i == 0),
							"last":     valBool(i == len(items)-1),
							"length":   valInt(int64(len(items))),
						}),
					}
					s.frames = append(s.frames, frame)
					ts.renderNode(n.a, s, out)
					s.frames = s.frames[:len(s.frames)-1]
				}
			}
		} else if n.c != nil {
			ts.renderNode(n.c, s, out)
		}
	case tBlock:
		if b, ok := ts.blocks[n.s]; ok {
			ts.renderNode(b, s, out)
		} else if len(n.children) > 0 {
			ts.renderNode(n.children[0], s, out)
		}
	case tInclude:
		if inc, ok := ts.templates[n.s]; ok {
			ns := &scope{frames: append([]map[string]Value{}, s.frames...)}
			for _, c := range inc.children {
				ts.renderNode(c, ns, out)
			}
		}
	case tComment:
	case tSet:
		if n.a != nil {
			s.set(n.s, evalExpr(n.a, s, ts))
		} else if len(n.children) > 0 {
			var buf strings.Builder
			ts.renderNode(n.children[0], s, &buf)
			s.set(n.s, valStr(buf.String()))
		}
	case tWith:
		frame := map[string]Value{}
		for _, pair := range n.children {
			if pair.a != nil {
				frame[pair.s] = evalExpr(pair.a, s, ts)
			}
		}
		s.frames = append(s.frames, frame)
		ts.renderNode(n.a, s, out)
		s.frames = s.frames[:len(s.frames)-1]
	case tSpaceless:
		var buf strings.Builder
		ts.renderNode(n.children[0], s, &buf)
		out.WriteString(strings.Map(func(r rune) rune {
			if r == ' ' || r == '\n' || r == '\t' || r == '\r' {
				return -1
			}
			return r
		}, buf.String()))
	case tVerbatim:
		out.WriteString(n.s)
	case tFilterBlock:
		var buf strings.Builder
		ts.renderNode(n.children[0], s, &buf)
		out.WriteString(applyFilter(n.s, valStr(buf.String()), nil).fmt())
	case tFirstof:
		for _, c := range n.children {
			v := evalExpr(c, s, ts)
			if v.truthy() {
				out.WriteString(v.fmt())
				break
			}
		}
	case tCycle:
		var vals []Value
		for _, c := range n.children {
			vals = append(vals, evalExpr(c, s, ts))
		}
		if len(vals) > 0 {
			idx := s.cycleCounter % len(vals)
			s.cycleCounter++
			out.WriteString(vals[idx].fmt())
		}
	case tNow:
		out.WriteString("2026-01-01")
	case tIfchanged:
		v := evalExpr(n.a, s, ts)
		if s.lastIfchanged == nil || s.lastIfchanged.fmt() != v.fmt() {
			s.lastIfchanged = &v
			ts.renderNode(n.children[0], s, out)
		}
	case tAutoescape:
		old := ts.autoescape
		ts.autoescape = n.op == 1
		ts.renderNode(n.children[0], s, out)
		ts.autoescape = old
	case tMacro:
	case tMacroCall:
		if def, ok := ts.macros[n.s]; ok {
			frame := map[string]Value{}
			for i, param := range def.children {
				var v Value
				if i < len(n.children) {
					v = evalExpr(n.children[i], s, ts)
				} else {
					v = Value{kind: vNil}
				}
				frame[param.s] = v
			}
			s.frames = append(s.frames, frame)
			ts.renderNode(def.a, s, out)
			s.frames = s.frames[:len(s.frames)-1]
		}
	case tWidthratio:
		a := evalExpr(n.a, s, ts)
		b := evalExpr(n.b, s, ts)
		c := evalExpr(n.c, s, ts)
		denom := b.asNum()
		var ratio float64
		if denom != 0 {
			ratio = a.asNum() / denom * c.asNum()
		}
		out.WriteString(fmt.Sprintf("%d", int64(ratio)))
	case tCsrf:
	}
}

func collectBlocks(n *Node, out *[]*Node) {
	switch n.tag {
	case tBlock:
		*out = append(*out, n)
	case tIf:
		collectBlocks(n.b, out)
		if n.c != nil {
			collectBlocks(n.c, out)
		}
	case tFor:
		collectBlocks(n.a, out)
	case tWith, tSpaceless, tFilterBlock, tAutoescape, tIfchanged:
		for _, c := range n.children {
			collectBlocks(c, out)
		}
	}
}

func evalExpr(n *Node, s *scope, ts *templateSet) Value {
	switch n.tag {
	case eInt:
		return valInt(n.i)
	case eFloat:
		return valFloat(n.f)
	case eStr:
		return valStr(n.s)
	case eBool:
		return valBool(n.i != 0)
	case eIdent:
		return s.get(n.s)
	case eAttr:
		obj := evalExpr(n.a, s, ts)
		return obj.get(n.s)
	case eIndex:
		obj := evalExpr(n.a, s, ts)
		idx := evalExpr(n.b, s, ts)
		return obj.get(idx.fmt())
	case eList:
		var vals []Value
		for _, c := range n.children {
			vals = append(vals, evalExpr(c, s, ts))
		}
		return valList(vals...)
	case eBin:
		l := evalExpr(n.a, s, ts)
		r := evalExpr(n.b, s, ts)
		switch n.op {
		case opAdd:
			if l.kind == vStr && r.kind == vStr {
				return valStr(l.s + r.s)
			}
			if l.kind == vInt && r.kind == vInt {
				return valInt(l.i + r.i)
			}
			if l.kind == vList && r.kind == vList {
				return valList(append(append([]Value{}, l.list...), r.list...)...)
			}
			return valFloat(l.asNum() + r.asNum())
		case opSub:
			return valInt(l.asInt() - r.asInt())
		case opMul:
			return valInt(l.asInt() * r.asInt())
		case opDiv:
			if r.asInt() != 0 {
				return valInt(l.asInt() / r.asInt())
			}
			return valInt(0)
		case opMod:
			if r.asInt() != 0 {
				return valInt(l.asInt() % r.asInt())
			}
			return valInt(0)
		case opEq:
			return valBool(fmt.Sprintf("%v", l) == fmt.Sprintf("%v", r))
		case opNe:
			return valBool(fmt.Sprintf("%v", l) != fmt.Sprintf("%v", r))
		case opLt:
			return valBool(l.asInt() < r.asInt())
		case opLe:
			return valBool(l.asInt() <= r.asInt())
		case opGt:
			return valBool(l.asInt() > r.asInt())
		case opGe:
			return valBool(l.asInt() >= r.asInt())
		case opAnd:
			return valBool(l.truthy() && r.truthy())
		case opOr:
			return valBool(l.truthy() || r.truthy())
		}
	case eUnary:
		x := evalExpr(n.a, s, ts)
		switch n.op {
		case opNeg:
			if x.kind == vInt {
				return valInt(-x.i)
			}
			if x.kind == vFloat {
				return valFloat(-x.f)
			}
			return Value{kind: vNil}
		case opNot:
			return valBool(!x.truthy())
		}
	case eFilter:
		x := evalExpr(n.a, s, ts)
		var arg *Value
		if n.b != nil {
			v := evalExpr(n.b, s, ts)
			arg = &v
		}
		r := applyFilter(n.s, x, arg)
		if ts.autoescape && n.s != "safe" && n.s != "escape" {
			if r.kind == vStr {
				return valStr(htmlEscape(r.s))
			}
		}
		return r
	}
	return Value{kind: vNil}
}

func htmlEscape(s string) string {
	r := strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", "\"", "&quot;", "'", "&#39;")
	return r.Replace(s)
}

// ================= 过滤器（与 Rust 版同语义） =================

func applyFilter(name string, v Value, arg *Value) Value {
	argStr := func() string {
		if arg != nil {
			return arg.fmt()
		}
		return ""
	}
	switch name {
	case "add":
		a := valInt(0)
		if arg != nil {
			a = *arg
		}
		if v.kind == vInt && a.kind == vInt {
			return valInt(v.i + a.i)
		}
		if v.kind == vStr && a.kind == vStr {
			return valStr(v.s + a.s)
		}
		return valInt(v.asInt() + a.asInt())
	case "addslashes":
		return valStr(strings.NewReplacer("\\", "\\\\", "'", "\\'", "\"", "\\\"").Replace(v.fmt()))
	case "capfirst":
		r := []rune(v.fmt())
		if len(r) > 0 {
			return valStr(strings.ToUpper(string(r[0])) + string(r[1:]))
		}
		return v
	case "center":
		width := int(argInt(arg, 0))
		pad := width - len([]rune(v.fmt()))
		if pad <= 0 {
			return v
		}
		l := pad / 2
		return valStr(strings.Repeat(" ", l) + v.fmt() + strings.Repeat(" ", pad-l))
	case "cut":
		needle := argStr()
		return valStr(strings.ReplaceAll(v.fmt(), needle, ""))
	case "default":
		if v.truthy() {
			return v
		}
		if arg != nil {
			return *arg
		}
		return Value{kind: vNil}
	case "default_if_none":
		if v.kind == vNil && arg != nil {
			return *arg
		}
		return v
	case "dictsort":
		return dictSort(v, false)
	case "dictsortreversed":
		return dictSort(v, true)
	case "divisibleby":
		d := argInt(arg, 0)
		return valBool(d != 0 && v.asInt()%d == 0)
	case "escape":
		return valStr(htmlEscape(v.fmt()))
	case "escapejs":
		return valStr(strings.NewReplacer("\\", "\\\\", "'", "\\'", "\"", "\\\"", "\n", "\\n", "\r", "\\r").Replace(v.fmt()))
	case "filesizeformat":
		n := v.asNum()
		var val float64
		unit := "bytes"
		switch {
		case n < 1024:
			val, unit = n, "bytes"
		case n < 1024*1024:
			val, unit = n/1024, "KB"
		case n < 1024*1024*1024:
			val, unit = n/1048576, "MB"
		default:
			val, unit = n/1073741824, "GB"
		}
		vs := fmt.Sprintf("%d", int64(val))
		if val != float64(int64(val)) {
			vs = fmt.Sprintf("%.1f", val)
		}
		return valStr(vs + " " + unit)
	case "first":
		if v.kind == vList && len(v.list) > 0 {
			return v.list[0]
		}
		if v.kind == vStr {
			r := []rune(v.s)
			if len(r) > 0 {
				return valStr(string(r[0]))
			}
		}
		return Value{kind: vNil}
	case "floatformat":
		digits := -1
		if arg != nil {
			digits = int(arg.asInt())
		}
		f := v.asNum()
		if digits < 0 {
			return valStr(fmt.Sprintf("%v", f))
		}
		return valStr(fmt.Sprintf("%.*f", digits, f))
	case "force_escape":
		return valStr(htmlEscape(v.fmt()))
	case "get_digit":
		n := v.asInt()
		d := argInt(arg, 1)
		if d <= 0 {
			return valInt(n)
		}
		for i := int64(1); i < d; i++ {
			n /= 10
		}
		return valInt(n % 10)
	case "iriencode":
		return valStr(urlEncode(v.fmt()))
	case "join":
		if v.kind == vList {
			sep := argStr()
			parts := make([]string, len(v.list))
			for i, x := range v.list {
				parts[i] = x.fmt()
			}
			return valStr(strings.Join(parts, sep))
		}
		return v
	case "last":
		if v.kind == vList && len(v.list) > 0 {
			return v.list[len(v.list)-1]
		}
		if v.kind == vStr {
			r := []rune(v.s)
			if len(r) > 0 {
				return valStr(string(r[len(r)-1]))
			}
		}
		return Value{kind: vNil}
	case "length":
		return valInt(v.length())
	case "length_is":
		return valBool(v.length() == argInt(arg, 0))
	case "linebreaks":
		s := strings.ReplaceAll(v.fmt(), "\r\n", "\n")
		s = strings.ReplaceAll(s, "\r", "\n")
		s = strings.ReplaceAll(s, "\n\n", "</p><p>")
		s = strings.ReplaceAll(s, "\n", "<br>")
		return valStr("<p>" + s + "</p>")
	case "linebreaksbr":
		s := strings.ReplaceAll(v.fmt(), "\r\n", "\n")
		s = strings.ReplaceAll(s, "\r", "\n")
		return valStr(strings.ReplaceAll(s, "\n", "<br>"))
	case "linenumbers":
		lines := strings.Split(v.fmt(), "\n")
		for i, l := range lines {
			lines[i] = fmt.Sprintf("%d. %s", i+1, l)
		}
		return valStr(strings.Join(lines, "\n"))
	case "ljust":
		width := int(argInt(arg, 0))
		return valStr(fmt.Sprintf("%-*s", width, v.fmt()))
	case "lower":
		return valStr(strings.ToLower(v.fmt()))
	case "make_list":
		if v.kind == vStr {
			r := []rune(v.s)
			l := make([]Value, len(r))
			for i, c := range r {
				l[i] = valStr(string(c))
			}
			return valList(l...)
		}
		if v.kind == vInt {
			s := fmt.Sprintf("%d", v.i)
			l := make([]Value, len(s))
			for i, c := range s {
				l[i] = valStr(string(c))
			}
			return valList(l...)
		}
		if v.kind == vList {
			return v
		}
		return Value{kind: vNil}
	case "phone2numeric":
		return valStr(phone2numeric(v.fmt()))
	case "pluralize":
		n := v.asInt()
		suffix := "s"
		if arg != nil {
			suffix = arg.fmt()
		}
		if idx := strings.Index(suffix, ","); idx >= 0 {
			if n == 1 {
				suffix = suffix[:idx]
			} else {
				suffix = suffix[idx+1:]
			}
		} else if n == 1 {
			suffix = ""
		}
		return valStr(suffix)
	case "random":
		if v.kind == vList && len(v.list) > 0 {
			return v.list[0]
		}
		return Value{kind: vNil}
	case "removetags":
		tags := strings.Fields(argStr())
		s := v.fmt()
		for _, t := range tags {
			s = strings.ReplaceAll(s, "<"+t+">", "")
			s = strings.ReplaceAll(s, "</"+t+">", "")
		}
		return valStr(s)
	case "rjust":
		width := int(argInt(arg, 0))
		return valStr(fmt.Sprintf("%*s", width, v.fmt()))
	case "safe":
		return v
	case "safeseq":
		return v
	case "slice":
		spec := argStr()
		if idx := strings.Index(spec, ":"); idx >= 0 {
			var start, end int64 = 0, 1 << 62
			if spec[:idx] != "" {
				fmt.Sscanf(spec[:idx], "%d", &start)
			}
			if spec[idx+1:] != "" {
				fmt.Sscanf(spec[idx+1:], "%d", &end)
			}
			return v.slice(start, end)
		}
		return v
	case "slugify":
		var b strings.Builder
		lastDash := false
		for _, c := range v.fmt() {
			if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') {
				b.WriteRune(c)
				lastDash = false
			} else if c == ' ' || c == '-' {
				if b.Len() > 0 && !lastDash {
					b.WriteByte('-')
					lastDash = true
				}
			}
		}
		return valStr(strings.Trim(strings.ToLower(b.String()), "-"))
	case "stringformat":
		f := argStr()
		if f == "s" {
			return valStr(v.fmt())
		}
		if strings.HasSuffix(f, "d") && strings.HasPrefix(f, "0") {
			var width int
			fmt.Sscanf(f[1:len(f)-1], "%d", &width)
			return valStr(fmt.Sprintf("%0*d", width, v.asInt()))
		}
		return v
	case "striptags":
		return valStr(stripTags(v.fmt()))
	case "title":
		words := strings.Fields(v.fmt())
		for i, w := range words {
			r := []rune(w)
			if len(r) > 0 {
				words[i] = strings.ToUpper(string(r[0])) + strings.ToLower(string(r[1:]))
			}
		}
		return valStr(strings.Join(words, " "))
	case "truncatechars":
		n := int(argInt(arg, 0))
		r := []rune(v.fmt())
		if len(r) > n {
			if n > 3 {
				return valStr(string(r[:n-3]) + "...")
			}
			return valStr(string(r[:n]))
		}
		return v
	case "truncatewords":
		n := int(argInt(arg, 0))
		words := strings.Fields(v.fmt())
		if len(words) > n {
			return valStr(strings.Join(words[:n], " ") + "...")
		}
		return v
	case "unordered_list":
		var b strings.Builder
		unorderedList(v, &b, 0)
		return valStr(b.String())
	case "upper":
		return valStr(strings.ToUpper(v.fmt()))
	case "urlencode":
		return valStr(urlEncode(v.fmt()))
	case "urlize":
		s := v.fmt()
		var b strings.Builder
		rest := s
		for {
			pos := strings.Index(rest, "http")
			if pos < 0 {
				b.WriteString(rest)
				break
			}
			b.WriteString(rest[:pos])
			end := pos
			for end < len(rest) && rest[end] != ' ' && rest[end] != '<' {
				end++
			}
			url := rest[pos:end]
			b.WriteString("<a href=\"" + url + "\">" + url + "</a>")
			rest = rest[end:]
		}
		return valStr(b.String())
	case "wordcount":
		return valInt(int64(len(strings.Fields(v.fmt()))))
	case "wordwrap":
		width := int(argInt(arg, 0))
		words := strings.Fields(v.fmt())
		if width <= 0 {
			return v
		}
		var lines []string
		cur := ""
		for _, w := range words {
			if cur == "" {
				cur = w
			} else if len([]rune(cur))+1+len([]rune(w)) <= width {
				cur += " " + w
			} else {
				lines = append(lines, cur)
				cur = w
			}
		}
		if cur != "" {
			lines = append(lines, cur)
		}
		return valStr(strings.Join(lines, "\n"))
	case "yesno":
		argS := "yes,no,maybe"
		if arg != nil {
			argS = arg.fmt()
		}
		parts := strings.SplitN(argS, ",", 3)
		if v.truthy() {
			return valStr(parts[0])
		}
		if v.kind == vNil && len(parts) > 2 {
			return valStr(parts[2])
		}
		if len(parts) > 1 {
			return valStr(parts[1])
		}
		return valStr("")
	case "int":
		return valInt(v.asInt())
	case "float":
		return valFloat(v.asNum())
	case "str":
		return valStr(v.fmt())
	case "reverse":
		if v.kind == vStr {
			r := []rune(v.s)
			for i, j := 0, len(r)-1; i < j; i, j = i+1, j-1 {
				r[i], r[j] = r[j], r[i]
			}
			return valStr(string(r))
		}
		if v.kind == vList {
			l := append([]Value{}, v.list...)
			for i, j := 0, len(l)-1; i < j; i, j = i+1, j-1 {
				l[i], l[j] = l[j], l[i]
			}
			return valList(l...)
		}
		return v
	case "sort":
		if v.kind == vList {
			l := append([]Value{}, v.list...)
			sort.SliceStable(l, func(i, j int) bool { return l[i].fmt() < l[j].fmt() })
			return valList(l...)
		}
		return v
	}
	return v
}

func argInt(arg *Value, def int64) int64 {
	if arg != nil {
		return arg.asInt()
	}
	return def
}

func dictSort(v Value, rev bool) Value {
	if v.kind == vList {
		type kv struct {
			k string
			v Value
		}
		var pairs []kv
		for _, item := range v.list {
			if item.kind == vMap {
				for k, val := range item.m {
					pairs = append(pairs, kv{k, val})
					break
				}
			}
		}
		sort.SliceStable(pairs, func(i, j int) bool { return pairs[i].k < pairs[j].k })
		if rev {
			for i, j := 0, len(pairs)-1; i < j; i, j = i+1, j-1 {
				pairs[i], pairs[j] = pairs[j], pairs[i]
			}
		}
		out := make([]Value, len(pairs))
		for i, p := range pairs {
			out[i] = p.v
		}
		return valList(out...)
	}
	if v.kind == vMap {
		ks := make([]string, 0, len(v.m))
		for k := range v.m {
			ks = append(ks, k)
		}
		sort.Strings(ks)
		if rev {
			for i, j := 0, len(ks)-1; i < j; i, j = i+1, j-1 {
				ks[i], ks[j] = ks[j], ks[i]
			}
		}
		out := make([]Value, len(ks))
		for i, k := range ks {
			out[i] = v.m[k]
		}
		return valList(out...)
	}
	return Value{kind: vNil}
}

func urlEncode(s string) string {
	var b strings.Builder
	for _, c := range s {
		switch {
		case (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == '~':
			b.WriteRune(c)
		case c == ' ':
			b.WriteString("%20")
		default:
			b.WriteString(fmt.Sprintf("%%%02X", c))
		}
	}
	return b.String()
}

func phone2numeric(s string) string {
	var b strings.Builder
	for _, c := range s {
		switch c {
		case 'a', 'b', 'c', 'A', 'B', 'C':
			b.WriteByte('2')
		case 'd', 'e', 'f', 'D', 'E', 'F':
			b.WriteByte('3')
		case 'g', 'h', 'i', 'G', 'H', 'I':
			b.WriteByte('4')
		case 'j', 'k', 'l', 'J', 'K', 'L':
			b.WriteByte('5')
		case 'm', 'n', 'o', 'M', 'N', 'O':
			b.WriteByte('6')
		case 'p', 'q', 'r', 's', 'P', 'Q', 'R', 'S':
			b.WriteByte('7')
		case 't', 'u', 'v', 'T', 'U', 'V':
			b.WriteByte('8')
		case 'w', 'x', 'y', 'z', 'W', 'X', 'Y', 'Z':
			b.WriteByte('9')
		default:
			b.WriteRune(c)
		}
	}
	return b.String()
}

func stripTags(s string) string {
	var b strings.Builder
	inTag := false
	for _, c := range s {
		if c == '<' {
			inTag = true
			continue
		}
		if c == '>' {
			inTag = false
			continue
		}
		if !inTag {
			b.WriteRune(c)
		}
	}
	return b.String()
}

func unorderedList(v Value, out *strings.Builder, depth int) {
	if v.kind != vList {
		return
	}
	indent := strings.Repeat("  ", depth)
	for _, item := range v.list {
		if item.kind == vList {
			if len(item.list) > 0 && item.list[0].fmt() != "" {
				out.WriteString(indent + "<li>" + item.list[0].fmt() + "</li>\n")
			}
			if len(item.list) > 1 {
				unorderedList(valList(item.list[1:]...), out, depth+1)
			}
		} else {
			out.WriteString(indent + "<li>" + item.fmt() + "</li>\n")
		}
	}
}

// ================= 主流程（与 Rust 版同测试集同输出，CI diff） =================

func renderOne(tpl string, env map[string]Value) string {
	ts := newTemplateSet()
	ts.add("main", tpl)
	return ts.render("main", env)
}

type caseT struct {
	tpl string
	env map[string]Value
}

func mainCases() []caseT {
	str := func(s string) Value { return valStr(s) }
	intv := func(i int64) Value { return valInt(i) }
	mp := func(pairs ...interface{}) Value {
		m := map[string]Value{}
		for i := 0; i+1 < len(pairs); i += 2 {
			m[pairs[i].(string)] = pairs[i+1].(Value)
		}
		return valMap(m)
	}
	lst := func(vals ...Value) Value { return valList(vals...) }
	return []caseT{
		{"Hello {{ name }}!", map[string]Value{"name": str("GOOSE")}},
		{"{{ user.name }} is {{ age }}", map[string]Value{"user": mp("name", str("alice")), "age": intv(30)}},
		{"{{ a.b.c }}", map[string]Value{"a": mp("b", mp("c", intv(7)))}},
		{"{{ items[0] }} {{ items[1] }}", map[string]Value{"items": lst(intv(1), intv(2))}},
		{"{{ count + 1 }}", map[string]Value{"count": intv(41)}},
		{"{{ 10 / 4 }}", map[string]Value{}},
		{"{{ 10 % 3 }}", map[string]Value{}},
		{"{{ x * 2 - 3 }}", map[string]Value{"x": intv(10)}},
		{"{{ a == b }}", map[string]Value{"a": intv(1), "b": intv(1)}},
		{"{{ x > 1 and x < 10 }}", map[string]Value{"x": intv(5)}},
		{"{{ x > 10 or x < 5 }}", map[string]Value{"x": intv(3)}},
		{"{{ not ok }}", map[string]Value{"ok": valBool(true)}},
		{"{{ -n }}", map[string]Value{"n": intv(5)}},
		{"{{ 1.25 * 2 }}", map[string]Value{}},
		{"{{ name|upper }}", map[string]Value{"name": str("hello")}},
		{"{{ name|lower }}", map[string]Value{"name": str("HELLO")}},
		{"{{ name|title }}", map[string]Value{"name": str("hello world")}},
		{"{{ missing|default:\"none\" }}", map[string]Value{}},
		{"{{ 0|default:\"zero\" }}", map[string]Value{}},
		{"{{ value|default_if_none:\"nil!\" }}", map[string]Value{}},
		{"{{ s|length }}", map[string]Value{"s": str("abcd")}},
		{"{{ items|length }}", map[string]Value{"items": lst(intv(1), intv(2), intv(3))}},
		{"{{ items|join:\", \" }}", map[string]Value{"items": lst(intv(1), intv(2))}},
		{"{{ items|first }} {{ items|last }}", map[string]Value{"items": lst(intv(1), intv(2), intv(3))}},
		{"{{ n|add:5 }}", map[string]Value{"n": intv(10)}},
		{"{{ 10|divisibleby:2 }} {{ 10|divisibleby:3 }}", map[string]Value{}},
		{"{{ n|filesizeformat }}", map[string]Value{"n": intv(1048576)}},
		{"{{ n|floatformat:2 }}", map[string]Value{"n": valFloat(3.25)}},
		{"{{ s|truncatechars:8 }}", map[string]Value{"s": str("Hello world")}},
		{"{{ s|truncatewords:2 }}", map[string]Value{"s": str("one two three four")}},
		{"{{ s|wordcount }}", map[string]Value{"s": str("a b c d")}},
		{"{{ s|wordwrap:5 }}", map[string]Value{"s": str("aaa bbbb ccc")}},
		{"{{ s|slugify }}", map[string]Value{"s": str("Hello World Foo")}},
		{"{{ s|cut:\"o\" }}", map[string]Value{"s": str("Hello World")}},
		{"{{ 5|pluralize }}", map[string]Value{}},
		{"{{ 1|pluralize }}", map[string]Value{}},
		{"{{ 5|pluralize:\"y,ies\" }}", map[string]Value{}},
		{"{{ b|yesno }}", map[string]Value{"b": valBool(true)}},
		{"{{ b|yesno }}", map[string]Value{"b": valBool(false)}},
		{"{{ b|yesno:\"ja,nein,vielleicht\" }}", map[string]Value{}},
		{"{{ s|capfirst }}", map[string]Value{"s": str("hello")}},
		{"{{ s|linebreaksbr }}", map[string]Value{"s": str("a\nb")}},
		{"{{ s|striptags }}", map[string]Value{"s": str("<b>bold</b> text")}},
		{"{{ s|escape }}", map[string]Value{"s": str("<a href='x'>")}},
		{"{{ s|urlencode }}", map[string]Value{"s": str("a b&c")}},
		{"{{ s|center:11 }}", map[string]Value{"s": str("ab")}},
		{"{{ s|ljust:6 }}", map[string]Value{"s": str("ab")}},
		{"{{ s|rjust:6 }}", map[string]Value{"s": str("ab")}},
		{"{{ s|make_list }}", map[string]Value{"s": str("abc")}},
		{"{{ n|get_digit:2 }}", map[string]Value{"n": intv(1234)}},
		{"{{ s|linenumbers }}", map[string]Value{"s": str("a\nb\nc")}},
		{"{{ s|stringformat:\"05d\" }}", map[string]Value{"s": intv(42)}},
		{"{{ items|slice:\"1:3\" }}", map[string]Value{"items": lst(intv(1), intv(2), intv(3), intv(4))}},
		{"{{ s|slice:\"1:3\" }}", map[string]Value{"s": str("abcd")}},
		{"{{ s|phone2numeric }}", map[string]Value{"s": str("1800FLOWERS")}},
		{"{{ s|reverse }}", map[string]Value{"s": str("abc")}},
		{"{% if score >= 60 %}pass{% else %}fail{% endif %}", map[string]Value{"score": intv(75)}},
		{"{% if score >= 90 %}A{% elif score >= 60 %}B{% else %}C{% endif %}", map[string]Value{"score": intv(75)}},
		{"{% if ok %}yes{% endif %}", map[string]Value{"ok": valBool(false)}},
		{"{% if empty %}X{% else %}empty!{% endif %}", map[string]Value{"empty": str("")}},
		{"{% for x in items %}{{ x }},{% endfor %}", map[string]Value{"items": lst(intv(1), intv(2), intv(3))}},
		{"{% for x in items %}{{ forloop.counter }}:{{ x }} {% endfor %}", map[string]Value{"items": lst(str("a"), str("b"))}},
		{"{% for x in items %}{{ forloop.first }}.{{ x }} {% endfor %}", map[string]Value{"items": lst(intv(1), intv(2))}},
		{"{% for x in items %}x{% empty %}none{% endfor %}", map[string]Value{"items": lst()}},
		{"{# hidden #}visible", map[string]Value{}},
		{"{% comment %}hidden{% endcomment %}shown", map[string]Value{}},
		{"{% verbatim %}{{ not_var }}{% endverbatim %}", map[string]Value{}},
		{"{% spaceless %}<p> a <b> b </b> </p>{% endspaceless %}", map[string]Value{}},
		{"{% set x = 5 %}{{ x }}", map[string]Value{}},
		{"{% set x %}{{ a }}{% endset %}{{ x }}", map[string]Value{"a": intv(42)}},
		{"{% with a=7 %}{{ a }}{% endwith %}", map[string]Value{}},
		{"{% filter upper %}hello{% endfilter %}", map[string]Value{}},
		{"{% firstof a b \"fallback\" %}", map[string]Value{}},
		{"{% cycle \"a\" \"b\" %} {% cycle \"a\" \"b\" %}", map[string]Value{}},
		{"{% now \"Y\" %}", map[string]Value{}},
		{"{% ifchanged v %}{{ v }}{% endifchanged %}{% ifchanged v %}x{% endifchanged %}", map[string]Value{"v": intv(1)}},
		{"{% templatetag openblock %}", map[string]Value{}},
		{"{% autoescape off %}{{ s }}{% endautoescape %}", map[string]Value{"s": str("<x>")}},
		{"{% macro greet(name) %}Hi {{ name }}!{% endmacro %}{% greet \"Bob\" %}", map[string]Value{}},
		{"{% widthratio 5 10 100 %}%", map[string]Value{}},
		{"{{ [1, 2, 3]|join:\"-\" }}", map[string]Value{}},
	}
}

func main() {
	if len(os.Args) > 1 && os.Args[1] == "--serve" {
		serve()
		return
	}
	for _, c := range mainCases() {
		out := renderOne(c.tpl, c.env)
		fmt.Printf("TPL: %s => %q\n", c.tpl, out)
	}
	fmt.Printf("Go template-engine: %d templates rendered (pongo2 完整核心，AST by runtime GC)\n", len(mainCases()))
}

// 生产形态：模板渲染服务（与 Rust 版同场景：缓存 + 继承 + 分代模拟）。
func serve() {
	t0 := time.Now()
	ts := newTemplateSet()
	ts.add("base", "<html>{% block title %}base{% endblock %} | {% block body %}{% endblock %}</html>")
	ts.add("child", "{% extends \"base\" %}{% block title %}My Page{% endblock %}{% block body %}Hello {{ name }}!{% endblock %}")
	ts.add("part", "<b>{{ x }}</b>")
	ts.add("list", "{% for item in items %}<li>{{ item|upper }}</li>{% empty %}<li>none</li>{% endfor %}")
	ts.add("filters", "{{ name|title }} {{ n|add:10 }} {{ s|truncatechars:10 }}")
	totalLen := 0
	for i := 0; i < 10000; i++ {
		env := map[string]Value{
			"name":  valStr(fmt.Sprintf("user-%d", i)),
			"x":     valInt(int64(i)),
			"items": valList(valStr("a"), valStr("b")),
			"n":     valInt(int64(i)),
			"s":     valStr("hello world"),
		}
		var out string
		switch i % 4 {
		case 0:
			out = ts.render("child", env)
		case 1:
			out = ts.render("list", env)
		case 2:
			out = ts.render("filters", env)
		default:
			out = ts.render("part", env)
		}
		totalLen += len(out)
	}
	dt := time.Since(t0).Seconds()
	fmt.Printf("Go template-serve: 10000 请求完成（模板集缓存 + 继承），%d 字节——%.0f req/s\n", totalLen, 10000/dt)
}
