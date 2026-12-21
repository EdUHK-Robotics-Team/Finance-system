"""真实程序只检查协议。保存与输入都在临时目录中用模拟镜像测试。"""
from datetime import date
from pathlib import Path
from tempfile import TemporaryDirectory
import os, subprocess, sys, json, base64

def check_finance(cli, saved):
    """用本机 Finance 校验两张模拟图，不读取账号，不创建草稿。"""
    def check(payload, *, error=False):
        result = subprocess.run([cli, 'check', '-'], text=True, capture_output=True,
                                input=json.dumps(payload, ensure_ascii=False))
        assert result.returncode == (1 if error else 0), result.stderr
        reply = json.loads(result.stdout)
        assert reply['ok'] == (not error), reply
        return reply

    form = json.loads(subprocess.check_output([cli, 'template'], text=True))
    form['date'] = date.today().isoformat()
    form['evidence'] = {'delivered': [saved['order']], 'payment': [saved['payment']], 'photo': []}
    assert Path(saved['order']).read_bytes() != Path(saved['payment']).read_bytes()
    good = check(form)
    assert good['ready'] and not good['problems'], good
    assert good['titles'] == [p['title'] for p in form['products']]
    assert not check(dict(form, expected_total='0.01'))['ready']
    form['products'][0]['title_verbatim'] = False
    assert not check(form)['ready']
    form['products'][0]['title_verbatim'] = True
    form['evidence']['payment'] = [saved['payment'] + '.missing']
    check(form, error=True)
    print('OK Finance 本机检查通过，已验证两类凭证、原文标题、金额不符及缺图')

def session(binary, sandbox, control=False, simulated=False, foreground=False):
    args = [binary] + (['--control'] if control else []) + (['--foreground'] if foreground else [])
    proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                            env=dict(os.environ, TEST_OUTPUT=str(sandbox / 'Downloads')))
    count=0
    def rpc(method, params=None, note=False):
        nonlocal count
        count+=1
        request={'jsonrpc':'2.0','method':method,'params':params or {}}
        if not note: request['id']=count
        proc.stdin.write(json.dumps(request)+'\n')
        proc.stdin.flush()
        if note: return
        r=json.loads(proc.stdout.readline())
        assert r['id']==count and r['jsonrpc']=='2.0',r
        return r
    def call(tool, fail=False, **kwargs):
        r=rpc('tools/call',{'name':tool,'arguments':kwargs})['result']
        assert r.get('isError',False)==fail,(tool,r.get('content',[{}])[0])
        return r['content']
    def view():
        block=call('mirror_view')
        frame=json.loads(block[0]['text'])
        assert frame['width']==640 and frame['height']==1280
        assert block[1]['mimeType']=='image/png'
        return frame['frame'],base64.b64decode(block[1]['data'])
    try:
        assert rpc('tools/list')['error']['code']==-32002
        init=rpc('initialize',{'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'test','version':'1'}})
        assert init['result']['protocolVersion']=='2025-06-18'
        rpc('notifications/initialized',note=True)
        assert rpc('ping')['result']=={}
        funcs={t['name'] for t in rpc('tools/list')['result']['tools']}
        expected={'mirror_status','mirror_view','mirror_save','mirror_pairs'}
        if control: expected.update(['mirror_focus','mirror_tap','mirror_scroll','mirror_order_number'])
        if foreground: expected.remove('mirror_order_number')
        assert funcs==expected
        assert rpc('unknown')['error']['code']==-32601
        if not simulated: return
        state = json.loads(call('mirror_status')[0]['text'])
        assert state['simulated'] and state['control']==control and state['foregroundPointer']==foreground
        call('mirror_view',True,mode='desktop')
        call('mirror_view',True,path='outside')
        if control:
            def act(name='mirror_tap',fail=False,x=320,y=640,**kw):
                token,_=view()
                call(name,fail,frame=token,x=x,y=y,**kw)
            act()
            act(fail=foreground,gesture='hold')
            act('mirror_scroll',direction='down')
            act('mirror_scroll',direction='up')
            act('mirror_order_number',foreground,order='000000-000000000000')
            act('mirror_order_number',True,order='hello')
            act('mirror_order_number',True,order='000000-000000000000\n')
            act(fail=True,x=900)
            act(fail=True,x=True)
            act(fail=True,y=8)
            for mod in ['moved','changed']:
                token,_=view()
                marker=sandbox/mod
                marker.touch()
                call('mirror_tap',True,frame=token,x=320,y=640)
                marker.unlink()
            return
        reading=call('mirror_view',mode='ocr')
        assert len(reading)==1 and reading[0]['type']=='text'
        lines=json.loads(reading[0]['text'])['ocr']
        assert any('120' in line['text'] and line['y']>640 for line in lines),lines
        token,data=view()
        call('mirror_tap',True,frame=token,x=320,y=640)
        call('mirror_save',True,frame=token,kind='photo',name='电机座')
        for bad in ['../a','绘图工具配件','a/b','非法.jpg','\n','']:
            call('mirror_save',True,frame=view()[0],kind='order',name=bad)
        call('mirror_save',True,frame=token,kind='order',name='电机座')
        folder=sandbox/'Downloads'
        saved={}
        for kind, sub in [('order','原始记录'),('payment','付款记录')]:
            # 两类证明要用不同的画面。付款预览后切回原图，仍应保存预览帧。
            marker = sandbox/'changed'
            if kind == 'payment': marker.touch()
            token,data=view()
            if marker.exists(): marker.unlink()
            else: marker.touch()
            result=call('mirror_save',frame=token,kind=kind,name='电机座')
            saved[kind]=json.loads(result[0]['text'])['saved']
            if marker.exists(): marker.unlink()
            dest=folder/sub/'电机座.png'
            assert Path(saved[kind]) == dest
            assert data[:4]==b'\x89PNG' and dest.read_bytes()==data
            assert dest.stat().st_mode & 0o077==0
            call('mirror_save',True,frame=token,kind=kind,name='复用')
            call('mirror_save',True,frame=view()[0],kind=kind,name='电机座')
            assert dest.read_bytes()==data
        if os.environ.get('FINANCE_CLI'):
            check_finance(os.environ['FINANCE_CLI'], saved)
        (folder/'原始记录'/'插头.JPG').write_bytes(b'simulated')
        call('mirror_save',True,frame=view()[0],kind='order',name='插头')
        listing=json.loads(call('mirror_pairs')[0]['text'])
        assert listing['paired']==['电机座'] and listing['orderOnly']==['插头']
        (folder/'原始记录'/'电机座.jpg').write_bytes(b'simulated')
        assert json.loads(call('mirror_pairs')[0]['text'])['ambiguous']==['电机座']
        (folder/'原始记录').rename(folder/'other')
        (folder/'原始记录').symlink_to(folder/'other')
        call('mirror_save',True,frame=view()[0],kind='order',name='测试')
        assert not (folder/'other'/'测试.png').exists()
    finally:
        proc.stdin.close()
        assert proc.wait(timeout=10)==0
        print('OK', 'simulated' if simulated else 'protocol only', 'foreground' if foreground else 'control' if control else 'default',count,'messages')

for mode,pointer in [(False,False),(True,False),(True,True)]:
    with TemporaryDirectory() as td:
        session(sys.argv[1],Path(td),mode,False,pointer)
        session(sys.argv[2],Path(td),mode,True,pointer)
for options in [['--foreground'],['--foreground','--control'],['--control','--other']]:
    proc = subprocess.run([sys.argv[1], *options],input=b'',capture_output=True)
    assert proc.returncode==2 and b'Usage' in proc.stderr
