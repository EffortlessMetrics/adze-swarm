f"{x!r}" f"{x:>{w}.{p}f}" f"{x:%Y-%m-%d}" f'{a["b"]}' f"{a["b"]}"
f"""a "quoted" {x
  + 1} b""" rf"\{x}\n{{}}" f"\N{EM DASH} {x}" f"\{x}" f"{x=}" f"{x = !r:^20}"
f"{ {1: 2}[1] }" f"{'a' if b else 'c'}" f"{(lambda x: 1)}" f"{x,}" f"{*a, b}" f"{yield}" f"{f"{f"{1}"}"}"
f"{x!=y}" f"{x:=5}" f"{x==y}" f'''{
a # comment
}''' F"" fr'' U"a" '\\' 'a\
b' "" '' """""" '''a''b''' """a\"""b"""
f'{x:{'a'}}' f"{x:{y:{z}}}" f"#{x}#" f"{x}{y}" f"  {x}  " f"{{{x}}}" f"{x:a{y}b{z}c}"
x = Rb'\'' b"\""
