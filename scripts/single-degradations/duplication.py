#!/usr/bin/env python3
# Contains text from zguesmi/clean-vs-messy-code-for-ai-agents,
# commit a06816e54741f525870b068db22b4e3ee1e3ea80 (Apache-2.0).
# We changed the upstream text for this generator; see THIRD-PARTY-NOTICES.md.
"""Build a rule-duplication variant from verified clean text, without imports."""
import argparse
import ast
import hashlib
import json
import shutil
from pathlib import Path

SOURCE = TREE = TARGET = None


def replace(path, old, new):
    p = TARGET/'invoicing'/path
    s = p.read_text()
    if s.count(old) != 1:
        raise ValueError(f'{path}: expected unique fragment, found {s.count(old)}')
    p.write_text(s.replace(old, new))


def imports(text, prefix):
    module = ast.parse(text)
    node = module.body[0]
    if not (isinstance(node, ast.Expr) and isinstance(node.value, ast.Constant) and isinstance(node.value.value, str)):
        raise ValueError('expected module docstring')
    lines = text.splitlines(keepends=True)
    lines.insert(node.end_lineno, '\n' + prefix)
    return ''.join(lines)


def build(source: Path, target: Path):
    global SOURCE, TREE, TARGET
    SOURCE, TARGET = source, target
    TREE = SOURCE / 'variants/large-clean-codebase'
    manifest = json.loads((SOURCE/'clean-vs-messy.manifest.json').read_text())['files']
    expected = {k for k in manifest if k.startswith('variants/large-clean-codebase/')}
    if not expected: raise ValueError('empty manifest')
    seen = set()
    for p in sorted(TREE.rglob('*')):
        if p.is_symlink(): raise ValueError('symlink')
        if p.is_file():
            n = p.relative_to(SOURCE).as_posix(); seen.add(n)
            if n not in expected or hashlib.sha256(p.read_bytes()).hexdigest() != manifest[n]['sha256']:
                raise ValueError(f'changed input: {n}')
    if seen != expected: raise ValueError('missing inputs')
    if TARGET.exists() or TREE.resolve() in TARGET.resolve().parents: raise ValueError('unsafe target')
    shutil.copytree(TREE, TARGET)
    tax_text = (TREE/'invoicing/tax/calculation.py').read_text()
    tax_ast = ast.parse(tax_text)
    tax_fn = next(n for n in tax_ast.body if isinstance(n, ast.FunctionDef) and n.name == 'tax_lines')
    tax_line = next(n for n in ast.walk(tax_fn) if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id == 'TaxLine')
    tax_expression = ast.get_source_segment(tax_text, tax_line.args[3])
    tax_dependencies = {n.id for n in ast.walk(tax_line.args[3]) if isinstance(n, ast.Name)} - {'taxable_amount', 'rate', 'round_to_cents'}
    tax_imports = ''.join(f'from invoicing.tax.calculation import {name}\n' for name in sorted(tax_dependencies))
    proration_text = (TREE/'invoicing/subscriptions/proration.py').read_text()
    used_fn = next(n for n in ast.parse(proration_text).body if isinstance(n, ast.FunctionDef) and n.name == 'days_used')
    used_return = next(n for n in used_fn.body if isinstance(n, ast.Return))
    used_expression = ast.get_source_segment(proration_text, used_return.value)
    balance_text = (TREE/'invoicing/payments/balances.py').read_text()
    open_fn = next(n for n in ast.parse(balance_text).body if isinstance(n, ast.FunctionDef) and n.name == 'is_open')
    open_return = next(n for n in open_fn.body if isinstance(n, ast.Return))
    open_expression = ast.get_source_segment(balance_text, open_return.value)
    open_dependencies = {n.id for n in ast.walk(open_return.value) if isinstance(n, ast.Name)} - {'amount'}
    open_imports = ''.join(f'from invoicing.payments.balances import {name}\n' for name in sorted(open_dependencies))
    totals='documents/totals.py'
    replace(totals, '    subtotal = lines_subtotal(line_items)\n', '    return _calculate_totals(line_items, customer, coupon, tax_table, on, tax_lines)\n\n\ndef _calculate_totals(line_items, customer, coupon, tax_table, on, tax_line_fn):\n    subtotal = lines_subtotal(line_items)\n')
    replace(totals, '    lines = _tax_lines_for(line_items, net, rates)\n', '    lines = _tax_lines_for(line_items, net, rates, tax_line_fn)\n')
    replace(totals, 'def _tax_lines_for(line_items: Sequence[LineItem], net: Decimal, rates: TaxRates | None) -> tuple[TaxLine, ...]:', 'def _tax_lines_for(line_items: Sequence[LineItem], net: Decimal, rates: TaxRates | None, tax_line_fn) -> tuple[TaxLine, ...]:')
    replace(totals, '    return tax_lines(subtotals_by_category(line_items), net, rates)\n', '    return tax_line_fn(subtotals_by_category(line_items), net, rates)\n')
    for file, name, old in [
        ('credit_notes/credit_note.py', '_credit_tax_lines', 'return calculate_totals(self._line_items, self._customer, self._coupon, self._tax_table, self._issue_date)'),
        ('orders/order.py', '_order_tax_lines', 'return calculate_totals(self.line_items, self._customer, self._coupon, self._tax_table, self._order_date)'),
        ('subscriptions/renewal.py', '_renewal_tax_lines', 'return calculate_totals(\n')]:
        p=TARGET/'invoicing'/file
        text=p.read_text()
        text += f'''\n\ndef {name}(category_subtotals, net, rates):
    lines = []
    for category, taxable_amount in split_net(category_subtotals, net).items():
        rate = rates.rate_for(category)
        if rate > 0:
            lines.append(TaxLine(category, rate, taxable_amount, {tax_expression}))
    return tuple(lines)
'''
        text = imports(text, 'from invoicing.core.money import round_to_cents\nfrom invoicing.tax.calculation import TaxLine, split_net\nfrom invoicing.documents.totals import _calculate_totals\n' + tax_imports)
        p.write_text(text)
        if file.endswith('renewal.py'):
            replace(file, old, 'return _calculate_totals(\n')
            replace(file, '        on,\n    )\n', '        on,\n        _renewal_tax_lines,\n    )\n')
        else:
            replace(file, old, old.replace('calculate_totals(', '_calculate_totals(').removesuffix(')') + ', ' + name + ')')
    changes='subscriptions/changes.py'
    replace(changes, '    subscription.require_active("end its period")\n', '    return _credit_unused_days(subscription, on, reason, unused_amount)\n\n\ndef _credit_unused_days(subscription, on, reason, amount_fn):\n    subscription.require_active("end its period")\n')
    replace(changes, '    amount = unused_amount(subscription.billed_price_with(plan, on), start, end, on)\n', '    amount = amount_fn(subscription.billed_price_with(plan, on), start, end, on)\n')
    replace(changes, '    subscription.require_active("change its plan")\n', '    return _plan_change(subscription, plan, on, unused_amount)\n\n\ndef _plan_change(subscription, plan, on, amount_fn):\n    subscription.require_active("change its plan")\n')
    replace(changes, '        credit=unused_amount(subscription.billed_price_with(current, on), start, end, on),\n        charge=unused_amount(subscription.billed_price_with(plan, on), start, end, on),', '        credit=amount_fn(subscription.billed_price_with(current, on), start, end, on),\n        charge=amount_fn(subscription.billed_price_with(plan, on), start, end, on),')
    sub='subscriptions/subscription.py'
    replace(sub, 'credit_note = changes.credit_unused_days(self, on, "Subscription paused")', 'credit_note = changes._credit_unused_days(self, on, "Subscription paused", _pause_unused_amount)')
    replace(sub, 'plan_change = changes.plan_change(self, plan, on)', 'plan_change = changes._plan_change(self, plan, on, _plan_unused_amount)')
    for file, names in [(sub, ['_pause_unused_amount', '_plan_unused_amount']), ('reporting/deferred.py', ['_deferred_unused_amount'])]:
        p=TARGET/'invoicing'/file
        text=p.read_text()
        text=imports(text, 'from invoicing.core.dates import days_between\nfrom invoicing.core.money import round_to_cents\nfrom invoicing.subscriptions.proration import period_days\n')
        for name in names:
            text += f'''\n\ndef {name}(price, period_start, period_end, on):
    total_days = period_days(period_start, period_end)
    used = {used_expression}
    return round_to_cents(price * (total_days - used) / total_days)
'''
        p.write_text(text)
    replace('reporting/deferred.py', 'return unused_amount(subscription.billed_price_with(subscription.plan, on), start, end, on)', 'return _deferred_unused_amount(subscription.billed_price_with(subscription.plan, on), start, end, on)')
    for file in ('reporting/aging.py', 'payments/dunning.py', 'reporting/statement.py'):
        if open_imports:
            p = TARGET/'invoicing'/file
            p.write_text(imports(p.read_text(), open_imports))
    replace('reporting/aging.py', '        if not is_open(amount):\n            continue\n        customer = invoice.customer', f'        if not ({open_expression}):\n            continue\n        customer = invoice.customer')
    replace('payments/dunning.py', 'if level and is_open(amount) and not ledger.is_disputed', f'if level and ({open_expression}) and not ledger.is_disputed')
    replace('reporting/statement.py', '        if is_open(amount):\n            items.append(OpenItem', f'        if {open_expression}:\n            items.append(OpenItem')
    replace('subscriptions/proration.py', 'days_used is the one place that counts used days. Cancel, pause, plan change\nand deferred revenue all go through unused_amount, which calls it.\n', '')
    replace('subscriptions/changes.py', '    Cancel and pause use it. The note has one line with the unused amount.\n', '    The note has one line with the unused amount.\n')
    replace('tax/calculation.py', 'This module holds the one tax rule of the library. Every document that\ncarries tax gets its tax lines from tax_lines, through calculate_totals.\n', '')
    balance = TARGET/'invoicing/payments/balances.py'
    text = balance.read_text().replace('open_amount and is_open are the one rule for "still to pay". The ledger, the\nreports and the reminders all call them.\n', '')
    balance.write_text(text)
    print('built', TARGET)

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    build(args.source, args.target)
