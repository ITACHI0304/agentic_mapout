#include <assert.h>
#include <stdlib.h>
#include "adlist.h"

void *zmalloc(size_t size) { abort(); }
void zfree(void *ptr) { abort(); }
static void callback(void *ptr) { abort(); }

static void setup(list *l, listNode *nodes, int count) {
    *l = (list){0};
    l->len = count;
    l->head = nodes;
    l->tail = nodes + count - 1;
    for (int i = 0; i < count; i++) {
        nodes[i].prev = i ? nodes + i - 1 : NULL;
        nodes[i].next = i+1 == count ? NULL : nodes+i+1;
        nodes[i].value = nodes+i;
    }
}
static void check(list *l, listNode **expected, int count) {
    assert(l->len == count);
    listNode *p = l->head, *q = l->tail;
    for (int i=0; i<count; ++i) {
        assert(p == expected[i] && q == expected[count-i-1]);
        assert(p->value == p);
        p = p->next;
        q = q->prev;
    }
    assert(!p && !q);
}
int main(void) {
    list a,b;
    listNode v[8], *left[8], *right[8];
    for (int same=0; same<=1; same++)
    for (int start=0; start<5; start++)
    for (int end=start; end<5; end++)
    for (int pos=0; pos<=(same ? 5 : 3); pos++) {
        setup(&a,v,5); setup(&b,v+5,3);
        int na=0, nb=0;
        list *dst=same ? &a : &b;
        int length=same ? 5 : 3;
        listNode *before=pos==length ? NULL : v+(same?0:5)+pos;
        assert(listMoveRange(dst,&a,v+start,v+end,before)==1);
        for(int i=0; i<=length; ++i) {
            if(i==pos) for(int j=start;j<=end;++j) right[nb++]=v+j;
            if(i<length && (!same || i<start || i>end)) right[nb++]=v+(same?0:5)+i;
        }
        check(dst,right,nb);
        if(!same) {
            for(int i=0;i<5;i++) if(i<start||i>end) left[na++]=v+i;
            check(&a,left,na);
        }
    }
    setup(&a,v,5); setup(&b,v+5,3);
    for(int i=0;i<8;i++) left[i]=v+i;
    assert(!listMoveRange(&b,&a,v+2,v,NULL));
    assert(!listMoveRange(&b,&a,v+6,v+7,NULL));
    assert(!listMoveRange(&b,&a,v,v+2,v+3));
    assert(!listMoveRange(NULL,&a,v,v,NULL));
    assert(!listMoveRange(&b,&a,NULL,v,NULL));
    b.free=callback;
    assert(!listMoveRange(&b,&a,v,v+1,NULL));
    check(&a,left,5); check(&b,left+5,3);
    b.free=NULL;
    list empty={0};
    assert(listMoveRange(&empty,&a,v,v+4,NULL));
    check(&a,left,0); check(&empty,left,5);
}
