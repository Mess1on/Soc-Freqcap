# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
from decisions import locate


def wire(root):
    path = root/'socfreqd.c'
    text = path.read_text()
    for name,call in {
        'read_file':'rs_read_file(path,buf,len)',
        'read_num':'rs_read_number(path,NULL)',
        'read_signed':'(int)rs_read_number(path,out)',
        'write_text':'rs_write_line(path,s,O_WRONLY,NULL)',
        'write_text_file':'rs_write_line(path,s,O_WRONLY|O_CREAT|O_TRUNC,NULL)',
        'write_num':'rs_write_line(path,b,flags,&errno)',
        'write_str':'rs_write_line(path,val,flags,&errno)',
    }.items():
        h,_,_,body,end = locate(text,name)
        prep = ''
        if name in ('write_num','write_str'):
            prep=body[1:body.index('  int fd = open(path, flags);')]
            if name=='write_num':prep+='  static _Thread_local _Alignas(64) char b[32]; snprintf(b,sizeof b,"%ld\\n",val);\n'
        text=text[:h.end()]+'\n'+prep+'  return '+call+';\n}'+text[end:]
    marker='static int read_file('
    assert text.count(marker)==1
    path.write_text(text.replace(marker,'''extern int rs_read_file(const char *,char *,size_t);
extern long rs_read_number(const char *,long *);
extern int rs_write_line(const char *,const char *,int,int *);
_Static_assert(EIO==5 && sizeof(long)==8,"node ABI");
'''+marker))
