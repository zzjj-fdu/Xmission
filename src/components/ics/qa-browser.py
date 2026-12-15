from pathlib import Path
from playwright.sync_api import sync_playwright
root=Path(__file__).resolve().parent
with sync_playwright() as p:
 b=p.chromium.launch(channel='msedge',headless=True);c=b.new_context();page=c.new_page();page.route('http://ics.local/**',lambda r:r.fulfill(content_type='text/html',body='<meta charset="utf-8"><main id="root"></main>'));page.goto('http://ics.local/');page.add_style_tag(path=str(root/'qa-bundle.css'));page.add_script_tag(path=str(root/'qa-bundle.js'))
 page.get_by_role('button',name='导入校园日历文件',exact=True).click()
 page.get_by_label('来源标记',exact=False).fill('synthetic-school')
 page.get_by_label('起始日期').fill('2026-12-01');page.get_by_label('结束日期').fill('2026-12-31')
 page.get_by_label('选择ICS文件').set_input_files({'name':'synthetic.ics','mimeType':'text/calendar','buffer':b'BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:synthetic\nSUMMARY:Synthetic class\nDTSTART;TZID=Asia/Shanghai:20261201T090000\nDTEND;TZID=Asia/Shanghai:20261201T100000\nEND:VEVENT\nEND:VCALENDAR'})
 page.get_by_role('button',name='预览',exact=True).click();page.get_by_text('Synthetic class',exact=True).wait_for()
 assert page.evaluate('window.received===undefined');page.get_by_label('类型 Synthetic class').select_option('deadline')
 page.get_by_role('button',name='确认导入 1 项').click();page.get_by_role('status').filter(has_text='已导入 1 项').wait_for();assert page.evaluate("received.items[0].kind==='deadline' && received.items[0].start==='2026-12-01T01:00:00.000Z'")
 page.screenshot(path=str(root/'synthetic-confirm.png'),full_page=True);print('PASS synthetic browser: file, range, preview, explicit type, confirmation only, UTC+8 conversion; storage callback substitute');b.close()


