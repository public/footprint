#!/usr/bin/env python3
# Contains text from zguesmi/clean-vs-messy-code-for-ai-agents,
# commit a06816e54741f525870b068db22b4e3ee1e3ea80 (Apache-2.0).
# We changed the upstream text for this generator; see THIRD-PARTY-NOTICES.md.
"""Build a consolidated-workflow candidate without importing dataset code."""
import argparse
import ast
import hashlib
import json
import shutil
import textwrap
from pathlib import Path

SOURCE = TARGET = TREE = None


def verified_copy():
    manifest = json.loads((SOURCE / 'clean-vs-messy.manifest.json').read_text())['files']
    expected = {k for k in manifest if k.startswith('variants/large-clean-codebase/')}
    if not expected:
        raise ValueError('empty manifest')
    seen = set()
    for path in sorted(TREE.rglob('*')):
        if path.is_symlink():
            raise ValueError('symlink')
        if path.is_file():
            name = path.relative_to(SOURCE).as_posix()
            seen.add(name)
            if name not in expected or hashlib.sha256(path.read_bytes()).hexdigest() != manifest[name]['sha256']:
                raise ValueError(f'changed input: {name}')
    if seen != expected:
        raise ValueError('missing inputs')
    if TARGET.exists() or TREE.resolve() in TARGET.resolve().parents:
        raise ValueError('unsafe target')
    shutil.copytree(TREE, TARGET)


def dispatch(relative, classname, dispatcher, names):
    path = TARGET / 'invoicing' / relative
    text = path.read_text()
    lines = text.splitlines(keepends=True)
    module = ast.parse(text)
    cls, = [n for n in module.body if isinstance(n, ast.ClassDef) and n.name == classname]
    methods = {n.name: n for n in cls.body if isinstance(n, ast.FunctionDef)}
    if dispatcher in methods:
        raise ValueError('dispatcher name in use')
    edits = []
    result = [f'    def {dispatcher}(self, operation, *arguments):\n']
    for name in names:
        node = methods[name]
        assert not node.decorator_list and not node.args.vararg and not node.args.kwarg
        args = [a.arg for a in node.args.posonlyargs + node.args.args + node.args.kwonlyargs]
        assert args.pop(0) == 'self'
        first = node.body[0]
        if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant) and isinstance(first.value.value, str):
            first = node.body[1]
        body = ''.join(lines[first.lineno - 1:node.end_lineno])
        result.append(f'        if operation == {name!r}:\n')
        if args:
            result.append('            ' + ', '.join(args) + (',' if len(args) == 1 else '') + ' = arguments\n')
        result.append(textwrap.indent(textwrap.dedent(body), '            '))
        if not body.endswith('\n'):
            result.append('\n')
        if not isinstance(node.body[-1], (ast.Return, ast.Raise)):
            result.append('            return None\n')
        call_args = ', '.join([repr(name)] + args)
        edits.append((first.lineno - 1, node.end_lineno, f'        return self.{dispatcher}({call_args})\n'))
    result.append("        raise ValueError('unknown operation')\n")
    edits.append((cls.end_lineno, cls.end_lineno, '\n' + ''.join(result)))
    for start, end, replacement in sorted(edits, reverse=True):
        lines[start:end] = [replacement]
    path.write_text(''.join(lines))


def replace_once(relative, old, new):
    path = TARGET / 'invoicing' / relative
    text = path.read_text()
    if text.count(old) != 1:
        raise ValueError(f'expected unique source in {relative}')
    path.write_text(text.replace(old, new))


def inline_unique_helpers():
    totals = 'documents/totals.py'
    replace_once(totals, '    lines = _tax_lines_for(line_items, net, rates)\n',
                 '    lines = () if rates is None else tax_lines(subtotals_by_category(line_items), net, rates)\n')
    replace_once(totals, 'def _tax_lines_for(line_items: Sequence[LineItem], net: Decimal, rates: TaxRates | None) -> tuple[TaxLine, ...]:\n    if rates is None:\n        return ()\n    return tax_lines(subtotals_by_category(line_items), net, rates)\n\n\n', '')
    credit = 'credit_notes/crediting.py'
    path = TARGET / 'invoicing' / credit
    text = path.read_text()
    node, = [n for n in ast.parse(text).body if isinstance(n, ast.FunctionDef) and n.name == '_take_requested']
    lines = text.splitlines(keepends=True)
    body = ''.join(lines[node.body[1].lineno - 1:node.body[-2].end_lineno])
    body = textwrap.indent(textwrap.dedent(body), '        ')
    replace_once(credit, '        chosen = _take_requested(remaining, lines)\n', body)
    replace_once(credit, ''.join(lines[node.lineno - 1:node.end_lineno]) + '\n\n', '')

    render = 'rendering/invoice_text.py'
    path = TARGET / 'invoicing' / render
    text = path.read_text()
    parsed = ast.parse(text)
    helpers = {n.name: n for n in parsed.body if isinstance(n, ast.FunctionDef) and n.name in {'_header', '_conditions'}}
    source_lines = text.splitlines(keepends=True)
    header = ''.join(source_lines[helpers['_header'].body[0].lineno - 1:helpers['_header'].body[-2].end_lineno]).replace('lines', 'header_lines')
    conditions = ''.join(source_lines[helpers['_conditions'].body[0].lineno - 1:helpers['_conditions'].body[-2].end_lineno]).replace('lines', 'condition_lines')
    old = '''    return layout.join_sections(
        [
            _header(invoice),
            [layout.item_row(item) for item in invoice.line_items],
            layout.summary_rows(invoice.totals, invoice.customer, invoice.coupon, invoice.tax_table),
            _conditions(invoice),
            layout.wrap(invoice.notes),
        ]
    )
'''
    new = header + '''    item_rows = [layout.item_row(item) for item in invoice.line_items]
    summary_rows = layout.summary_rows(invoice.totals, invoice.customer, invoice.coupon, invoice.tax_table)
''' + conditions + '''    return layout.join_sections([header_lines, item_rows, summary_rows, condition_lines, layout.wrap(invoice.notes)])
'''
    replace_once(render, old, new)
    for node in helpers.values():
        replace_once(render, ''.join(source_lines[node.lineno - 1:node.end_lineno]) + '\n\n', '')


def relocate_totals():
    relative = 'documents/totals.py'
    path = TARGET / 'invoicing' / relative
    text = path.read_text()
    lines = text.splitlines(keepends=True)
    node, = [n for n in ast.parse(text).body if isinstance(n, ast.FunctionDef) and n.name == 'calculate_totals']
    first = node.body[1]
    body = ''.join(lines[first.lineno - 1:node.end_lineno])
    order = TARGET / 'invoicing/orders/order.py'
    order_text = order.read_text()
    cls, = [n for n in ast.parse(order_text).body if isinstance(n, ast.ClassDef) and n.name == 'Order']
    order_lines = order_text.splitlines(keepends=True)
    method = '''\n    @staticmethod
    def _calculate_document_totals(line_items, customer, coupon, tax_table, on=None):
        from invoicing.documents.totals import (lines_subtotal, tier_discount, ZERO, tax_rates_for,
                                               tax_lines, subtotals_by_category, InvoiceTotals)
''' + textwrap.indent(textwrap.dedent(body), '        ')
    order_lines.insert(cls.end_lineno, method)
    order.write_text(''.join(order_lines))
    replace_once(relative, body, '''    from invoicing.orders.order import Order
    return Order._calculate_document_totals(line_items, customer, coupon, tax_table, on)
''')
    replace_once('orders/order.py', '        return calculate_totals(self.line_items, self._customer, self._coupon, self._tax_table, self._order_date)\n',
                 '        return self._calculate_document_totals(self.line_items, self._customer, self._coupon, self._tax_table, self._order_date)\n')


def merge_reports():
    specifications = [
        ('aging', 'aging_report', ['is_open', 'bucket_for', 'days_overdue', 'ZERO', '_row', 'AgingReport', '_totals_row']),
        ('revenue', 'revenue_report', ['ReportPeriod', '_add', 'net_by_category', 'TaxCategory', 'ZERO', 'RevenueRow', 'RevenueReport']),
        ('deferred', 'deferred_revenue', ['sum_amounts', '_deferred_amount']),
        ('tax_report', 'tax_report', ['ReportPeriod', '_Collector']),
        ('statement', 'customer_statement', ['ReportPeriod', 'PaymentError', '_entries', 'Statement', '_open_items']),
    ]
    combined = ['"""Build reports in one operation."""\n', 'from importlib import import_module\n\n', 'def report(operation, *arguments):\n']
    for module_name, name, bindings in specifications:
        relative = f'reporting/{module_name}.py'
        path = TARGET / 'invoicing' / relative
        text = path.read_text()
        lines = text.splitlines(keepends=True)
        node, = [n for n in ast.parse(text).body if isinstance(n, ast.FunctionDef) and n.name == name]
        first = node.body[1]
        body = ''.join(lines[first.lineno - 1:node.end_lineno])
        args = [a.arg for a in node.args.args]
        combined.append(f'    if operation == {name!r}:\n')
        combined.append(f'        module = import_module({("invoicing.reporting." + module_name)!r})\n')
        for binding in bindings:
            combined.append(f'        {binding} = module.{binding}\n')
        combined.append('        ' + ', '.join(args) + ' = arguments\n')
        combined.append(textwrap.indent(textwrap.dedent(body), '        '))
        if not isinstance(node.body[-1], (ast.Return, ast.Raise)):
            combined.append('        return None\n')
        replace_once(relative, body, '    from invoicing.reporting._report_operation import report\n' +
                     f'    return report({name!r}, ' + ', '.join(args) + ')\n')
    combined.append("    raise ValueError('unknown report')\n")
    (TARGET / 'invoicing/reporting/_report_operation.py').write_text(''.join(combined))


def build(source: Path, target: Path):
    global SOURCE, TARGET, TREE
    SOURCE, TARGET = source, target
    TREE = SOURCE / 'variants/large-clean-codebase'
    verified_copy()
    inline_unique_helpers()
    relocate_totals()
    merge_reports()
    dispatch('orders/order.py', 'Order', '_ship_operation', ['ship', 'ship_available', 'close_backorder'])
    dispatch('subscriptions/subscription.py', 'Subscription', '_change_operation', ['cancel', 'pause', 'resume', 'change_plan'])
    dispatch('payments/ledger.py', 'Ledger', '_post_operation', ['record_invoice', 'record_credit_note', 'record_payment', 'record_refund', 'write_off'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('target', type=Path)
    arguments = parser.parse_args()
    build(arguments.source, arguments.target)
