// Command go_ast_outline prints the tree that Go's own parser builds, in the
// notation of outline.rs. It regenerates tests/fixtures/*.outline:
//
//	go run tests/support/go_ast_outline.go FILE.go > FILE.outline
package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"strings"
)

func main() {
	for _, path := range os.Args[1:] {
		file, err := parser.ParseFile(token.NewFileSet(), path, nil, parser.SkipObjectResolution)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		out := "(file " + file.Name.Name
		for _, decl := range file.Decls {
			out += "\n" + declaration(decl)
		}
		fmt.Println(out + ")")
	}
}

func list(head string, items ...string) string {
	return "(" + strings.Join(append([]string{head}, items...), " ") + ")"
}

func declaration(decl ast.Decl) string {
	if f, ok := decl.(*ast.FuncDecl); ok {
		body := "_"
		if f.Body != nil {
			body = statement(f.Body)
		}
		return list("func", fields(f.Recv), f.Name.Name, fields(f.Type.TypeParams), fields(f.Type.Params), fields(f.Type.Results), body)
	}
	d := decl.(*ast.GenDecl)
	var specs []string
	for _, spec := range d.Specs {
		switch s := spec.(type) {
		case *ast.ImportSpec:
			specs = append(specs, list("spec", name(s.Name), s.Path.Value))
		case *ast.ValueSpec:
			specs = append(specs, list("spec", names(s.Names), expression(s.Type), expressions(s.Values)))
		case *ast.TypeSpec:
			alias := "_"
			if s.Assign.IsValid() {
				alias = "="
			}
			specs = append(specs, list("spec", s.Name.Name, fields(s.TypeParams), alias, expression(s.Type)))
		}
	}
	return list(d.Tok.String(), specs...)
}

func name(id *ast.Ident) string {
	if id == nil {
		return "_"
	}
	return id.Name
}

func names(ids []*ast.Ident) string {
	var out []string
	for _, id := range ids {
		out = append(out, id.Name)
	}
	return "(" + strings.Join(out, " ") + ")"
}

func fieldItems(l *ast.FieldList) []string {
	var out []string
	for _, f := range l.List {
		items := []string{names(f.Names), expression(f.Type)}
		if f.Tag != nil {
			items = append(items, f.Tag.Value)
		}
		out = append(out, list("field", items...))
	}
	return out
}

func fields(l *ast.FieldList) string {
	if l == nil {
		return "_"
	}
	return list("fields", fieldItems(l)...)
}

func each(values []ast.Expr) []string {
	var out []string
	for _, v := range values {
		out = append(out, expression(v))
	}
	return out
}

func expressions(values []ast.Expr) string {
	return "(" + strings.Join(each(values), " ") + ")"
}

func statements(list []ast.Stmt) []string {
	var out []string
	for _, s := range list {
		if _, empty := s.(*ast.EmptyStmt); !empty {
			out = append(out, statement(s))
		}
	}
	return out
}

func clauses(body *ast.BlockStmt) []string {
	var out []string
	for _, s := range body.List {
		guard, stmts := "default", []ast.Stmt(nil)
		switch c := s.(type) {
		case *ast.CaseClause:
			if c.List != nil {
				guard = expressions(c.List)
			}
			stmts = c.Body
		case *ast.CommClause:
			if c.Comm != nil {
				guard = statement(c.Comm)
			}
			stmts = c.Body
		}
		out = append(out, list("clause", append([]string{guard}, statements(stmts)...)...))
	}
	return out
}

func statement(s ast.Stmt) string {
	switch s := s.(type) {
	case nil:
		return "_"
	case *ast.DeclStmt:
		return list("decl", declaration(s.Decl))
	case *ast.ExprStmt:
		return list("expr", expression(s.X))
	case *ast.SendStmt:
		return list("send", expression(s.Chan), expression(s.Value))
	case *ast.IncDecStmt:
		return list("incdec", s.Tok.String(), expression(s.X))
	case *ast.AssignStmt:
		return list("assign", s.Tok.String(), expressions(s.Lhs), expressions(s.Rhs))
	case *ast.GoStmt:
		return list("go", expression(s.Call))
	case *ast.DeferStmt:
		return list("defer", expression(s.Call))
	case *ast.ReturnStmt:
		return list("return", each(s.Results)...)
	case *ast.BranchStmt:
		return list("branch", s.Tok.String(), name(s.Label))
	case *ast.BlockStmt:
		return list("block", statements(s.List)...)
	case *ast.IfStmt:
		return list("if", statement(s.Init), expression(s.Cond), statement(s.Body), statement(s.Else))
	case *ast.SwitchStmt:
		return list("switch", append([]string{statement(s.Init), expression(s.Tag)}, clauses(s.Body)...)...)
	case *ast.TypeSwitchStmt:
		return list("typeswitch", append([]string{statement(s.Init), statement(s.Assign)}, clauses(s.Body)...)...)
	case *ast.SelectStmt:
		return list("select", clauses(s.Body)...)
	case *ast.ForStmt:
		return list("for", statement(s.Init), expression(s.Cond), statement(s.Post), statement(s.Body))
	case *ast.RangeStmt:
		var targets []ast.Expr
		tok := "_"
		if s.Key != nil {
			targets, tok = append(targets, s.Key), s.Tok.String()
		}
		if s.Value != nil {
			targets = append(targets, s.Value)
		}
		return list("range", expressions(targets), tok, expression(s.X), statement(s.Body))
	case *ast.LabeledStmt:
		return list("label", s.Label.Name, statement(s.Stmt))
	}
	return fmt.Sprintf("?%T", s)
}

func expression(e ast.Expr) string {
	switch e := e.(type) {
	case nil:
		return "_"
	case *ast.Ident:
		return e.Name
	case *ast.BasicLit:
		return e.Value
	case *ast.BinaryExpr:
		return list("bin", e.Op.String(), expression(e.X), expression(e.Y))
	case *ast.UnaryExpr:
		return list("un", e.Op.String(), expression(e.X))
	case *ast.StarExpr:
		return list("star", expression(e.X))
	case *ast.ParenExpr:
		return list("paren", expression(e.X))
	case *ast.SelectorExpr:
		return list("sel", expression(e.X), e.Sel.Name)
	case *ast.IndexExpr:
		return list("index", expression(e.X), expression(e.Index))
	case *ast.IndexListExpr:
		return list("index", append([]string{expression(e.X)}, each(e.Indices)...)...)
	case *ast.SliceExpr:
		return list("slice", expression(e.X), expression(e.Low), expression(e.High), expression(e.Max))
	case *ast.TypeAssertExpr:
		if e.Type == nil {
			return list("assert", expression(e.X), "type")
		}
		return list("assert", expression(e.X), expression(e.Type))
	case *ast.CallExpr:
		items := append([]string{expression(e.Fun)}, each(e.Args)...)
		if e.Ellipsis.IsValid() {
			items = append(items, "...")
		}
		return list("call", items...)
	case *ast.CompositeLit:
		return list("lit", append([]string{expression(e.Type)}, each(e.Elts)...)...)
	case *ast.KeyValueExpr:
		return list("kv", expression(e.Key), expression(e.Value))
	case *ast.FuncLit:
		return list("funclit", expression(e.Type), statement(e.Body))
	case *ast.FuncType:
		return list("functype", fields(e.Params), fields(e.Results))
	case *ast.ArrayType:
		if _, inferred := e.Len.(*ast.Ellipsis); inferred {
			return list("array", "...", expression(e.Elt))
		}
		return list("array", expression(e.Len), expression(e.Elt))
	case *ast.MapType:
		return list("map", expression(e.Key), expression(e.Value))
	case *ast.ChanType:
		dir := map[ast.ChanDir]string{ast.SEND: "send", ast.RECV: "recv", ast.SEND | ast.RECV: "both"}[e.Dir]
		return list("chan", dir, expression(e.Value))
	case *ast.StructType:
		return list("struct", fieldItems(e.Fields)...)
	case *ast.InterfaceType:
		return list("interface", fieldItems(e.Methods)...)
	case *ast.Ellipsis:
		return list("ellipsis", expression(e.Elt))
	}
	return fmt.Sprintf("?%T", e)
}
