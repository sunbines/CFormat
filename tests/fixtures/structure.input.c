   struct nzfs_inode {
int   field;
    int unaligned;
 };
  static int test(struct inode* inode,
                  struct page *page, int * count,
                int other)
    {
        if (!inode) {
for (int i = 0; i < other; ++i)
                count[i] = 1;
     } else
              return -1;
      return other;
  }
