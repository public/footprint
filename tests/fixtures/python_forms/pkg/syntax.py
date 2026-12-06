import pkg.mods.m1, pkg.mods.m2 as two
from pkg.mods import (
    m3,  # a comment
    m4,
)
import pkg.mods.m5; import pkg.mods.m6
from pkg.mods \
    import m7


class C:
    from pkg.mods import m8


try:
    from pkg.mods import m9
except ImportError:
    pass

"""
import pkg.mods.mx
"""
s = "from pkg.mods import my"
# import pkg.mods.mz
x = 42  # """
